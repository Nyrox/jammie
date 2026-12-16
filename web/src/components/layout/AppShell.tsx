import { useEffect, useRef } from "react";
import { useMediaQuery } from "@/components/ui/hooks";
import { useBackClose } from "@/lib/backStack";
import { Outlet, useLocation } from "react-router";
import { X } from "lucide-react";
import { useUi } from "@/stores/ui";
import { cn } from "@/lib/utils";
import { ContextMenuRoot } from "@/components/ui/ContextMenu";
import { GlobalDialogs } from "@/components/menus/GlobalDialogs";
import { IconButton } from "@/components/ui/Button";
import { DevicesPanel } from "./DevicesPanel";
import { NowPlaying } from "./NowPlaying";
import { BottomNav } from "./BottomNav";
import { OfflineBanner } from "./OfflineBanner";
import { PlayerBar } from "./PlayerBar";
import { QueuePanel } from "./QueuePanel";
import { ScrollContext } from "./ScrollContext";
import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";

export function AppShell() {
  const scrollRef = useRef<HTMLDivElement>(null);
  const queueOpen = useUi((s) => s.queueOpen);
  const mobileNav = useUi((s) => s.mobileNavOpen);
  const coversScreen = useMediaQuery("(max-width: 1023px)");
  useBackClose(queueOpen && coversScreen, () => useUi.getState().setQueueOpen(false));
  useBackClose(mobileNav, () => useUi.getState().setMobileNav(false));
  const location = useLocation();

  // Scroll to top on navigation (keep position for back/forward is handled by browser history otherwise).
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
    // Below `lg` the queue covers the whole screen; following a link from it must show the page.
    if (!window.matchMedia("(min-width: 1024px)").matches) useUi.getState().setQueueOpen(false);
  }, [location.pathname]);

  return (
    <ScrollContext.Provider value={scrollRef}>
      <div className="flex h-full flex-col">
        <a
          href="#main"
          className="sr-only z-[100] rounded-lg bg-accent px-3 py-2 text-accent-fg focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
        >
          Skip to content
        </a>
        <OfflineBanner />
        <div className="flex min-h-0 flex-1">
          <aside className="hidden w-60 shrink-0 border-r border-line bg-surface lg:block">
            <Sidebar />
          </aside>
          {mobileNav && (
            <div className="fixed inset-0 z-50 lg:hidden">
              <div className="absolute inset-0 bg-black/60" onClick={() => useUi.getState().setMobileNav(false)} />
              <div className="absolute inset-y-0 left-0 w-72 bg-surface shadow-2xl">
                <IconButton label="Close menu" className="absolute top-3 right-2" onClick={() => useUi.getState().setMobileNav(false)}>
                  <X className="size-5" />
                </IconButton>
                <Sidebar />
              </div>
            </div>
          )}
          <main ref={scrollRef} id="main" className="relative min-w-0 flex-1 overflow-y-auto" tabIndex={-1}>
            <TopBar />
            <div className="mx-auto w-full max-w-[1800px] px-3 pt-4 pb-12 sm:px-4 md:px-8">
              <Outlet />
            </div>
          </main>
          <div
            className={cn(
              "shrink-0",
              queueOpen ? "fixed inset-0 z-40 bg-surface lg:static lg:z-auto lg:block" : "hidden",
            )}
          >
            {queueOpen && <QueuePanel />}
          </div>
        </div>
        <PlayerBar />
        <BottomNav />
        <NowPlaying />
        <DevicesPanel />
        <ContextMenuRoot />
        <GlobalDialogs />
      </div>
    </ScrollContext.Provider>
  );
}
