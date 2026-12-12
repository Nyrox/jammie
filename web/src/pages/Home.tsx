import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { Dices, Library, Upload } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { useOffline } from "@/stores/net";
import { useDownloads } from "@/stores/downloads";
import { useAuth } from "@/stores/auth";
import { offlineAlbums } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { AlbumCard, CardGrid } from "@/components/library/Cards";
import { MixCard, RecentTile } from "@/components/library/Mixes";
import { TrackList } from "@/components/library/TrackList";
import { Button, IconButton } from "@/components/ui/Button";
import { Empty, ErrorState, HScroll, Loading, Section } from "@/components/ui/Misc";
import { plural } from "@/lib/format";

function greeting(): string {
  const h = new Date().getHours();
  return h < 5 ? "Good night" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening";
}

function Shelf({ children }: { children: React.ReactNode }) {
  return <HScroll>{children}</HScroll>;
}
function ShelfItem({ children }: { children: React.ReactNode }) {
  return <div className="w-36 shrink-0 snap-start sm:w-44">{children}</div>;
}

export function HomePage() {
  const offline = useOffline();
  if (offline) return <OfflineHome />;
  return <OnlineHome />;
}

function OnlineHome() {
  const me = useAuth((s) => s.me);
  const home = useQuery({ queryKey: qk.home, queryFn: api.browse.home });
  const stats = useQuery({ queryKey: qk.libraryStats, queryFn: api.library.stats, staleTime: 5 * 60_000 });
  const random = useQuery({ queryKey: ["home", "random"], queryFn: () => api.browse.randomAlbums({ limit: 12, seed: Math.floor(Math.random() * 1e9) }), staleTime: Infinity });

  if (home.isPending) return <Loading />;
  if (home.isError) return <ErrorState error={home.error} retry={() => void home.refetch()} />;
  const h = home.data;
  const empty = stats.data?.albums === 0;

  return (
    <div>
      <h1 className="mb-1 text-3xl font-extrabold tracking-tight">
        {greeting()}
        {me ? <span className="text-muted">, {me.username}</span> : null}
      </h1>
      {stats.data && (
        <p className="mb-6 text-sm text-muted">
          {plural(stats.data.artists, "artist")} · {plural(stats.data.albums, "album")} · {plural(stats.data.tracks, "track")}
          {stats.data.needs_review > 0 && (
            <>
              {" · "}
              <Link to="/review" className="text-amber-300 hover:underline">
                {stats.data.needs_review} need review
              </Link>
            </>
          )}
        </p>
      )}

      {empty && (
        <Empty
          icon={<Library className="size-12" />}
          title="Your library is empty"
          action={
            <div className="flex gap-2">
              <Link to="/import">
                <Button variant="primary" icon={<Upload className="size-4" />}>
                  Import music
                </Button>
              </Link>
              <Link to="/search?tab=remote">
                <Button>Find music online</Button>
              </Link>
            </div>
          }
        >
          Upload files, import a server folder or your Jellyfin library, or download from YouTube, SoundCloud and Bandcamp.
        </Empty>
      )}

      {h.recent.length > 0 && (
        <section className="mb-8 grid grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-4">
          {h.recent.slice(0, 8).map((r, i) => (
            <RecentTile key={`${r.kind}-${r.id ?? i}`} r={r} />
          ))}
        </section>
      )}

      {h.mixes.length > 0 && (
        <Section title="Made for you" subtitle="Radios built from your listening — every track explains why it's there.">
          <Shelf>
            {h.mixes.map((m) => (
              <ShelfItem key={m.id}>
                <MixCard mix={m} />
              </ShelfItem>
            ))}
          </Shelf>
        </Section>
      )}

      {h.recently_added.length > 0 && (
        <Section title="Recently added" action={<SeeAll to="/albums?sort=added&order=desc" />}>
          <Shelf>
            {h.recently_added.map((a) => (
              <ShelfItem key={a.id}>
                <AlbumCard album={a} />
              </ShelfItem>
            ))}
          </Shelf>
        </Section>
      )}

      {h.top_albums_month.length > 0 && (
        <Section title="On repeat this month" action={<SeeAll to="/stats" />}>
          <Shelf>
            {h.top_albums_month.map((t) => (
              <ShelfItem key={t.album.id}>
                <AlbumCard album={t.album} subtitle={`${plural(t.plays, "play")}`} />
              </ShelfItem>
            ))}
          </Shelf>
        </Section>
      )}

      {h.top_tracks_month.length > 0 && (
        <Section title="Top tracks this month">
          <TrackList tracks={h.top_tracks_month.slice(0, 10).map((t) => t.track)} context={{ kind: "queue", id: null }} showPlays />
        </Section>
      )}

      {h.rediscover.length > 0 && (
        <Section title="Rediscover" subtitle="Albums you loved but haven't played in a while">
          <Shelf>
            {h.rediscover.map((a) => (
              <ShelfItem key={a.id}>
                <AlbumCard album={a} />
              </ShelfItem>
            ))}
          </Shelf>
        </Section>
      )}

      {h.loved_tracks.length > 0 && (
        <Section title="Loved tracks" action={<SeeAll to="/songs?q=loved:true" />}>
          <TrackList tracks={h.loved_tracks.slice(0, 10)} />
        </Section>
      )}

      {(random.data ?? h.random_albums).length > 0 && (
        <Section
          title="Random picks"
          action={
            <IconButton label="Shuffle picks" onClick={() => void random.refetch()}>
              <Dices className="size-4" />
            </IconButton>
          }
        >
          <CardGrid>
            {(random.data ?? h.random_albums).slice(0, 12).map((a) => (
              <AlbumCard key={a.id} album={a} />
            ))}
          </CardGrid>
        </Section>
      )}
    </div>
  );
}

function SeeAll({ to }: { to: string }) {
  return (
    <Link to={to} className="text-xs font-semibold text-muted uppercase hover:text-white">
      See all
    </Link>
  );
}

function OfflineHome() {
  const downloaded = useDownloads((s) => s.downloaded);
  const albums = useLiveQuery(() => offlineAlbums({ downloadedOnly: downloaded }, "added"), [downloaded]);
  return (
    <div>
      <h1 className="mb-1 text-3xl font-extrabold tracking-tight">{greeting()}</h1>
      <p className="mb-6 text-sm text-muted">You're offline — here's what's downloaded on this device.</p>
      {!albums ? (
        <Loading />
      ) : albums.length === 0 ? (
        <Empty title="Nothing downloaded yet">Pin albums, artists or playlists for offline listening while you're online.</Empty>
      ) : (
        <CardGrid>
          {albums.map((a) => (
            <AlbumCard key={a.id} album={a} />
          ))}
        </CardGrid>
      )}
    </div>
  );
}
