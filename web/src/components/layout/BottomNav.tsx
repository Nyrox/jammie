// Phones: tabs at the bottom (below the player bar), like a music app. Hidden from `lg` up,
// where the sidebar shows everything.
import { NavLink, useLocation } from "react-router";
import { Compass, Home, Library, Search } from "lucide-react";
import { cn } from "@/lib/utils";

const LIBRARY = ["/library", "/artists", "/albums", "/songs", "/genres", "/tags", "/playlists", "/downloads", "/stats", "/history", "/import", "/activity", "/review", "/duplicates", "/settings"];

export function BottomNav() {
  const { pathname } = useLocation();
  const inLibrary = LIBRARY.some((p) => pathname === p || pathname.startsWith(`${p}/`));
  const tab = (to: string, label: string, icon: React.ReactNode, active?: boolean) => (
    <NavLink
      to={to}
      end={to === "/"}
      className={({ isActive }) =>
        cn(
          "flex flex-1 flex-col items-center gap-0.5 py-2 text-[11px] font-medium transition",
          (active ?? isActive) ? "text-white" : "text-white/55 active:text-white",
        )
      }
    >
      {icon}
      {label}
    </NavLink>
  );
  return (
    <nav aria-label="Tabs" className="flex border-t border-line bg-surface pb-[env(safe-area-inset-bottom)] lg:hidden">
      {tab("/", "Home", <Home className="size-6" />)}
      {tab("/search", "Search", <Search className="size-6" />)}
      {tab("/discover", "Discover", <Compass className="size-6" />)}
      {tab("/library", "Library", <Library className="size-6" />, inLibrary)}
    </nav>
  );
}
