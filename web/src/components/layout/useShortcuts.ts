import { useEffect } from "react";
import { usePlayer } from "@/stores/player";
import { useUi } from "@/stores/ui";

function typing(e: KeyboardEvent): boolean {
  const t = e.target as HTMLElement | null;
  if (!t) return false;
  const tag = t.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || t.isContentEditable;
}

/** Widgets that handle arrow keys themselves. */
const OWN_ARROWS = "[role=grid],[role=menu],[role=listbox],[role=tablist],[role=slider],[role=radiogroup],[role=tree]";

/**
 * Global keyboard shortcuts: space, ←/→ seek, Shift+←/→ prev/next, Shift+↑/↓ volume, n/p, s, r, m,
 * q, f, /, Esc. Plain ↑/↓ are left alone so the page scrolls like any other web page.
 */
export function useShortcuts(): void {
  useEffect(() => {
    // The control that last got focus from a mouse/touch press. `:focus-visible` can't tell us
    // this: browsers switch the focused element to focus-visible as soon as a key is pressed.
    let pointerFocused: Element | null = null;
    const onPointerDown = (e: PointerEvent) => {
      pointerFocused = (e.target as Element | null)?.closest?.("button, [role=button], [role=switch], [role=tab], summary") ?? null;
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Tab") pointerFocused = null;
      // Ctrl/Cmd+K: jump to search from anywhere, even while typing elsewhere.
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && (e.key === "k" || e.key === "K")) {
        e.preventDefault();
        useUi.getState().setNowPlaying(false);
        window.dispatchEvent(new Event("jammie:focus-search"));
        return;
      }
      if (e.defaultPrevented || typing(e) || e.altKey || e.ctrlKey || e.metaKey) return;
      if (useUi.getState().menu) return;
      const target = e.target as HTMLElement | null;
      // Modal dialogs (other than the full-screen player) own the keyboard.
      if (target?.closest?.("[data-no-shortcuts]") || document.querySelector("[data-no-shortcuts]")) return;
      const p = usePlayer.getState();
      switch (e.key) {
        case " ": {
          const control = target?.closest?.("button, [role=button], [role=switch], [role=tab], [role=slider], summary") as HTMLElement | null;
          if (control) {
            // A keyboard user activating the focused control: let Space do its job.
            if (control !== pointerFocused) return;
            // Focus left behind by a mouse click (e.g. on Shuffle): Space should pause, not
            // click that button again.
            control.blur();
          }
          e.preventDefault();
          p.toggle();
          break;
        }
        case "ArrowRight":
          if (target?.closest?.(OWN_ARROWS)) return;
          e.preventDefault();
          if (e.shiftKey) p.next();
          else p.seekTo(p.positionMs + 10_000);
          break;
        case "ArrowLeft":
          if (target?.closest?.(OWN_ARROWS)) return;
          e.preventDefault();
          if (e.shiftKey) p.previous();
          else p.seekTo(Math.max(0, p.positionMs - 10_000));
          break;
        case "ArrowUp":
          if (!e.shiftKey || target?.closest?.(OWN_ARROWS)) return;
          e.preventDefault();
          p.setVolume(p.volume + 0.05);
          break;
        case "ArrowDown":
          if (!e.shiftKey || target?.closest?.(OWN_ARROWS)) return;
          e.preventDefault();
          p.setVolume(p.volume - 0.05);
          break;
        case "n":
        case "N":
          p.next();
          break;
        case "p":
        case "P":
          p.previous();
          break;
        case "s":
        case "S":
          p.toggleShuffle();
          break;
        case "r":
        case "R":
          p.cycleRepeat();
          break;
        case "m":
        case "M":
          p.toggleMute();
          break;
        case "q":
        case "Q":
          useUi.getState().toggleQueue();
          break;
        case "f":
        case "F":
          useUi.getState().setNowPlaying(!useUi.getState().nowPlayingOpen);
          break;
        case "l":
        case "L": {
          const ui = useUi.getState();
          const showing = ui.nowPlayingOpen && ui.nowPlayingTab === "lyrics";
          ui.setNowPlayingTab("lyrics");
          ui.setNowPlaying(!showing);
          break;
        }
        case "/":
          e.preventDefault();
          useUi.getState().setNowPlaying(false);
          window.dispatchEvent(new Event("jammie:focus-search"));
          break;
        case "Escape":
          if (useUi.getState().nowPlayingOpen) useUi.getState().setNowPlaying(false);
          else if (useUi.getState().devicesOpen) useUi.getState().setDevicesOpen(false);
          break;
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, []);
}
