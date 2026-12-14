// Entry points for the MilkDrop visualizer. The overlay (and Butterchurn with it) is code-split and
// only downloaded the first time the visualizer opens.
import { Component, lazy, Suspense, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AudioWaveform, X } from "lucide-react";
import { visualizerTap } from "@/audio/bridge";
import { useVisualizer } from "@/stores/visualizer";
import { IconButton, Spinner } from "@/components/ui/Button";

const loadOverlay = () => lazy(() => import("./VisualizerOverlay"));
let VisualizerOverlay = loadOverlay();

export function openVisualizer(): void {
  // Set up the Web Audio graph while we're still inside the click (autoplay policies).
  visualizerTap();
  useVisualizer.getState().setOpen(true);
}

export function VisualizerButton({ className, iconClassName = "size-4" }: { className?: string; iconClassName?: string }) {
  const open = useVisualizer((s) => s.open);
  return (
    <IconButton label="Visualizer" active={open} className={className} onClick={() => (open ? useVisualizer.getState().setOpen(false) : openVisualizer())}>
      <AudioWaveform className={iconClassName} />
    </IconButton>
  );
}

/** Mount once in the app shell; renders nothing until the visualizer is opened. */
export function VisualizerHost() {
  const open = useVisualizer((s) => s.open);
  if (!open) return null;
  return createPortal(
    <LoadBoundary>
      <Suspense
        fallback={
          <div className="fixed inset-0 z-[60] flex items-center justify-center bg-black text-white/70" role="status">
            <Spinner className="size-7" />
            <span className="sr-only">Loading visualizer…</span>
          </div>
        }
      >
        <VisualizerOverlay />
      </Suspense>
    </LoadBoundary>,
    document.body,
  );
}

/** Shows a closable message if the visualizer chunk fails to download (e.g. offline). */
class LoadBoundary extends Component<{ children: ReactNode }, { error: unknown }> {
  state = { error: null as unknown };
  static getDerivedStateFromError(error: unknown) {
    return { error };
  }
  render() {
    if (!this.state.error) return this.props.children;
    const close = () => {
      VisualizerOverlay = loadOverlay(); // retry the download next time
      useVisualizer.getState().setOpen(false);
    };
    return (
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Visualizer"
        className="fixed inset-0 z-[60] flex flex-col items-center justify-center gap-4 bg-black p-6 text-center"
        onKeyDown={(e) => e.key === "Escape" && close()}
      >
        <p className="max-w-sm text-sm text-white/80">The visualizer couldn't be loaded. Check your connection and try again.</p>
        <IconButton label="Close visualizer" autoFocus onClick={close}>
          <X className="size-5" />
        </IconButton>
      </div>
    );
  }
}
