import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { BarChart3 } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { StatsRange } from "@/api/types";
import { formatLongDuration, plural } from "@/lib/format";
import { bucketDays, localHours } from "@/lib/statsBuckets";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { BarList, ChartCard, ColumnChart, DataTable, StatTile } from "@/components/charts/Charts";
import { ArtistImage, Cover, Empty, ErrorState, Loading, PageHeader, Tabs } from "@/components/ui/Misc";

const RANGES: { value: StatsRange; label: string }[] = [
  { value: "week", label: "7 days" },
  { value: "month", label: "30 days" },
  { value: "quarter", label: "90 days" },
  { value: "year", label: "Year" },
  { value: "all", label: "All time" },
];

const hours = (ms: number) => `${(ms / 3_600_000).toLocaleString(undefined, { maximumFractionDigits: 1 })} h`;
const playsFmt = (n: number) => n.toLocaleString();

export function StatsPage() {
  const offline = useOffline();
  const [range, setRange] = useState<StatsRange>("month");
  const [metric, setMetric] = useState<"plays" | "time">("plays");
  const params = { range, limit: 10 };
  const overview = useQuery({ queryKey: qk.stats("overview", params), queryFn: () => api.stats.overview(params), enabled: !offline, placeholderData: (p) => p });
  const tracks = useQuery({ queryKey: qk.stats("tracks", params), queryFn: () => api.stats.topTracks(params), enabled: !offline, placeholderData: (p) => p });
  const albums = useQuery({ queryKey: qk.stats("albums", params), queryFn: () => api.stats.topAlbums(params), enabled: !offline, placeholderData: (p) => p });
  const artists = useQuery({ queryKey: qk.stats("artists", params), queryFn: () => api.stats.topArtists(params), enabled: !offline, placeholderData: (p) => p });

  const o = overview.data;
  const days = useMemo(() => (o ? bucketDays(o.by_day, range) : null), [o, range]);
  const hourly = useMemo(() => (o ? localHours(o.by_hour) : []), [o]);

  if (offline) return <Empty icon={<BarChart3 className="size-10" />} title="Stats need a connection" />;

  const fetching = overview.isFetching || tracks.isFetching;
  const dayData = (days?.buckets ?? []).map((b) => ({ key: b.key, label: b.label, title: b.title, value: metric === "plays" ? b.plays : b.ms }));
  const fmt = metric === "plays" ? playsFmt : hours;
  const hourData = hourly.map((v, h) => ({ key: String(h), label: String(h).padStart(2, "0"), title: `${String(h).padStart(2, "0")}:00–${String(h).padStart(2, "0")}:59`, value: v }));
  const genreTotal = o?.top_genres.reduce((s, g) => s + g.plays, 0) ?? 0;

  return (
    <div>
      <PageHeader title="Stats" subtitle="Your listening, from plays reported by every device.">
        <Tabs value={range} onChange={setRange} tabs={RANGES} />
      </PageHeader>
      {overview.isPending && <Loading />}
      {overview.isError && <ErrorState error={overview.error} retry={() => void overview.refetch()} />}
      {o && (
        <div className={cn("space-y-4 transition-opacity", fetching && "opacity-60")}>
          <div className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-5">
            <StatTile label="Plays" value={o.plays.toLocaleString()} />
            <StatTile label="Listening time" value={formatLongDuration(o.ms_played)} />
            <StatTile label="Different tracks" value={o.distinct_tracks.toLocaleString()} />
            <StatTile label="Different artists" value={o.distinct_artists.toLocaleString()} />
            <StatTile
              label="Skips"
              value={o.skips.toLocaleString()}
              sub={o.plays + o.skips > 0 ? `${Math.round((o.skips / (o.plays + o.skips)) * 100)}% of starts` : undefined}
            />
          </div>

          <ChartCard
            title={metric === "plays" ? `Plays per ${days?.unit}` : `Listening time per ${days?.unit}`}
            subtitle={
              <span className="inline-flex items-center gap-2">
                <button type="button" aria-pressed={metric === "plays"} className={cn("hover:text-white", metric === "plays" && "text-white underline")} onClick={() => setMetric("plays")}>
                  Plays
                </button>
                <button type="button" aria-pressed={metric === "time"} className={cn("hover:text-white", metric === "time" && "text-white underline")} onClick={() => setMetric("time")}>
                  Hours
                </button>
              </span>
            }
            table={<DataTable rows={dayData} valueLabel={metric === "plays" ? "Plays" : "Hours"} format={fmt} />}
          >
            <ColumnChart data={dayData} format={fmt} ariaLabel={`${metric === "plays" ? "Plays" : "Listening time"} per ${days?.unit}. Use the table view for exact values.`} />
          </ChartCard>

          <div className="grid gap-4 lg:grid-cols-2">
            <ChartCard
              title="Time of day"
              subtitle="Plays by hour, your local time"
              table={<DataTable rows={hourData} valueLabel="Plays" format={playsFmt} />}
            >
              <ColumnChart data={hourData} format={(v) => plural(v, "play")} ariaLabel="Plays by hour of day" labelEvery={3} height={160} />
            </ChartCard>
            <ChartCard title="Top genres" subtitle={genreTotal ? `Share of ${plural(genreTotal, "play")} with genre data` : undefined}>
              <BarList
                items={o.top_genres.slice(0, 8).map((g) => ({ key: g.genre.id, label: g.genre.name, value: g.plays, to: `/genres/${g.genre.id}` }))}
                format={(v) => (genreTotal ? `${Math.round((v / genreTotal) * 100)}%` : playsFmt(v))}
                empty="No genre data yet"
              />
            </ChartCard>
          </div>

          <div className="grid gap-4 xl:grid-cols-3">
            <ChartCard title="Top artists">
              <BarList
                items={(artists.data ?? []).map((t) => ({
                  key: t.artist.id,
                  label: t.artist.name,
                  value: t.plays,
                  to: `/artists/${t.artist.id}`,
                  sub: hours(t.ms_played),
                  image: <ArtistImage hash={t.artist.image} name={t.artist.name} size={64} className="size-9 shrink-0" />,
                }))}
                format={playsFmt}
              />
            </ChartCard>
            <ChartCard title="Top albums">
              <BarList
                items={(albums.data ?? []).map((t) => ({
                  key: t.album.id,
                  label: t.album.title,
                  value: t.plays,
                  to: `/albums/${t.album.id}`,
                  sub: t.album.artist_credit,
                  image: <Cover hash={t.album.cover} alt="" size={64} className="size-9 shrink-0" rounded="rounded" />,
                }))}
                format={playsFmt}
              />
            </ChartCard>
            <ChartCard title="Top tracks">
              <BarList
                items={(tracks.data ?? []).map((t) => ({
                  key: t.track.id,
                  label: t.track.title,
                  value: t.plays,
                  to: `/tracks/${t.track.id}`,
                  sub: t.track.artist_credit,
                  image: <Cover hash={t.track.cover} alt="" size={64} className="size-9 shrink-0" rounded="rounded" />,
                }))}
                format={playsFmt}
              />
            </ChartCard>
          </div>
          <p className="text-xs text-faint">Plays count when you listen to at least half a track or four minutes — the same rule Last.fm uses for scrobbles.</p>
        </div>
      )}
    </div>
  );
}
