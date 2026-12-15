import { Link, NavLink } from "react-router";
import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  BarChart3,
  Compass,
  Copy,
  Disc3,
  Download,
  History,
  Home,
  Import,
  ListMusic,
  Mic2,
  Music,
  Radio,
  ScanSearch,
  Search,
  Settings,
  Shapes,
  Tags,
} from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { cn } from "@/lib/utils";
import { useJobs } from "@/stores/jobs";
import { useDownloads } from "@/stores/downloads";
import { useOffline } from "@/stores/net";
import { useUi } from "@/stores/ui";
import { db } from "@/offline/db";
import { useLiveQuery } from "./useLiveQuery";
import { useMenus } from "@/components/menus/menus";

function Item({ to, icon, label, badge, end }: { to: string; icon: React.ReactNode; label: string; badge?: number; end?: boolean }) {
  return (
    <NavLink
      to={to}
      end={end}
      onClick={() => useUi.getState().setMobileNav(false)}
      className={({ isActive }) =>
        cn(
          "flex h-9 items-center gap-3 rounded-lg px-3 text-sm transition",
          isActive ? "bg-white/10 font-semibold text-white" : "text-white/70 hover:bg-white/5 hover:text-white",
        )
      }
    >
      <span className="text-current [&>svg]:size-[18px]">{icon}</span>
      <span className="flex-1 truncate">{label}</span>
      {!!badge && <span className="rounded-full bg-accent px-1.5 text-[10px] font-bold text-accent-fg">{badge}</span>}
    </NavLink>
  );
}

function Heading({ children }: { children: React.ReactNode }) {
  return <div className="mt-5 mb-1 px-3 text-[11px] font-semibold tracking-wider text-faint uppercase">{children}</div>;
}

export function Sidebar() {
  const active = useJobs((s) =>
    Object.values(s.jobs).filter((j) => !j.parent_id && (j.status === "queued" || j.status === "running")).length,
  );
  const pending = useDownloads((s) => s.pending + Object.keys(s.active).length);
  const offline = useOffline();
  const { data: playlists } = useQuery({ queryKey: qk.playlists, queryFn: api.playlists.list, enabled: !offline });
  const localPlaylists = useLiveQuery(() => db.playlists.toArray(), [], offline);
  const list = offline ? (localPlaylists ?? []).map((r) => r.data.playlist) : (playlists ?? []);
  const pinned = list.filter((p) => p.pinned).slice(0, 12);
  const menus = useMenus();
  const { data: review } = useQuery({ queryKey: qk.review, queryFn: api.metadata.review, enabled: !offline, staleTime: 120_000 });

  return (
    <nav aria-label="Main" className="flex h-full flex-col overflow-y-auto px-3 py-4">
      <Link
        to="/"
        onClick={() => useUi.getState().setMobileNav(false)}
        className="mb-4 flex items-center gap-2 self-start rounded-lg px-3"
        aria-label="Jammie — home"
      >
        <img src="/favicon.svg" alt="" className="size-7" />
        <span className="text-lg font-black tracking-tight">Jammie</span>
      </Link>
      <Item to="/" end icon={<Home />} label="Home" />
      <Item to="/search" icon={<Search />} label="Search" />
      <Item to="/discover" icon={<Compass />} label="Discover" />
      <Item to="/radio" icon={<Radio />} label="Radio" />
      <Heading>Library</Heading>
      <Item to="/artists" icon={<Mic2 />} label="Artists" />
      <Item to="/albums" icon={<Disc3 />} label="Albums" />
      <Item to="/songs" icon={<Music />} label="Songs" />
      <Item to="/genres" icon={<Shapes />} label="Genres" />
      <Item to="/tags" icon={<Tags />} label="Tags" />
      <Item to="/playlists" icon={<ListMusic />} label="Playlists" />
      <Item to="/downloads" icon={<Download />} label="Downloads" badge={pending} />
      <Heading>You</Heading>
      <Item to="/stats" icon={<BarChart3 />} label="Stats" />
      <Item to="/history" icon={<History />} label="History" />
      <Heading>Manage</Heading>
      <Item to="/import" icon={<Import />} label="Import" />
      <Item to="/activity" icon={<Activity />} label="Activity" badge={active} />
      <Item to="/review" icon={<ScanSearch />} label="Metadata review" badge={review?.length} />
      <Item to="/duplicates" icon={<Copy />} label="Duplicates" />
      <Item to="/settings" icon={<Settings />} label="Settings" />
      {pinned.length > 0 && (
        <>
          <Heading>Pinned playlists</Heading>
          {pinned.map((p) => (
            <NavLink
              key={p.id}
              to={`/playlists/${p.id}`}
              onClick={() => useUi.getState().setMobileNav(false)}
              onContextMenu={(e) => menus.playlist(e, p)}
              className={({ isActive }) =>
                cn(
                  "block truncate rounded-lg px-3 py-1.5 text-sm transition",
                  isActive ? "bg-white/10 text-white" : "text-white/65 hover:bg-white/5 hover:text-white",
                )
              }
              dir="auto"
            >
              {p.name}
            </NavLink>
          ))}
        </>
      )}
    </nav>
  );
}
