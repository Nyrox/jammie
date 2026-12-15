// Phones: the sidebar's library and management sections as one page (the Library tab).
import { Link } from "react-router";
import { Activity, BarChart3, ChevronRight, Copy, Disc3, Download, History, Import, ListMusic, Mic2, Music, ScanSearch, Settings, Shapes, Tags } from "lucide-react";
import { PageHeader } from "@/components/ui/Misc";

const GROUPS: [string, [string, string, React.ReactNode][]][] = [
  [
    "Library",
    [
      ["/playlists", "Playlists", <ListMusic key="p" />],
      ["/artists", "Artists", <Mic2 key="a" />],
      ["/albums", "Albums", <Disc3 key="al" />],
      ["/songs", "Songs", <Music key="s" />],
      ["/genres", "Genres", <Shapes key="g" />],
      ["/tags", "Tags", <Tags key="t" />],
      ["/downloads", "Downloads", <Download key="d" />],
    ],
  ],
  [
    "You",
    [
      ["/history", "History", <History key="h" />],
      ["/stats", "Stats", <BarChart3 key="st" />],
    ],
  ],
  [
    "Manage",
    [
      ["/import", "Import", <Import key="i" />],
      ["/activity", "Activity", <Activity key="ac" />],
      ["/review", "Metadata review", <ScanSearch key="r" />],
      ["/duplicates", "Duplicates", <Copy key="du" />],
      ["/settings", "Settings", <Settings key="se" />],
    ],
  ],
];

export function LibraryPage() {
  return (
    <div>
      <PageHeader title="Library" />
      <div className="space-y-6">
        {GROUPS.map(([title, items]) => (
          <section key={title}>
            <h2 className="mb-1 px-1 text-xs font-semibold tracking-wide text-muted uppercase">{title}</h2>
            <ul className="overflow-hidden rounded-xl bg-surface">
              {items.map(([to, label, icon]) => (
                <li key={to} className="border-b border-line last:border-0">
                  <Link to={to} className="flex items-center gap-4 px-4 py-3.5 active:bg-white/5 [&>svg:first-child]:size-5 [&>svg:first-child]:text-white/70">
                    {icon}
                    <span className="flex-1 font-medium">{label}</span>
                    <ChevronRight className="size-4 text-faint" />
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
