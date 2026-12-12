import { useEffect } from "react";
import { usePlayer } from "@/stores/player";
import { useUi } from "@/stores/ui";

function typing(e: KeyboardEvent): boolean {
  const t = e.target as HTMLElement | null;
  if (!t) return false;
  const tag = t.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || t.isContentEditable;
}

/** Global keyboard shortcuts: space, ←/→ seek, ↑/↓ volume, n/p, s, r, m, q, /, Esc. */
export function useShortcuts(): void {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || typing(e) || e.altKey || e.ctrlKey || e.metaKey) return;
      if (useUi.getState().menu) return;
      const p = usePlayer.getState();
      switch (e.key) {
        case " ":
          if ((e.target as HTMLElement)?.tagName === "BUTTON") return;
          e.preventDefault();
          p.toggle();
          break;
        case "ArrowRight":
          e.preventDefault();
          if (e.shiftKey) p.next();
          else p.seekTo(p.positionMs + 10_000);
          break;
        case "ArrowLeft":
          e.preventDefault();
          if (e.shiftKey) p.previous();
          else p.seekTo(Math.max(0, p.positionMs - 10_000));
          break;
        case "ArrowUp":
          if ((e.target as HTMLElement)?.closest?.("[role=grid],[role=menu],[role=listbox]")) return;
          e.preventDefault();
          p.setVolume(p.volume + 0.05);
          break;
        case "ArrowDown":
          if ((e.target as HTMLElement)?.closest?.("[role=grid],[role=menu],[role=listbox]")) return;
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
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
