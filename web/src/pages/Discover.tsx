import { useState } from "react";
import { Link } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Compass, Dices, Globe } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { SimilarArtist } from "@/api/types";
import { useOffline } from "@/stores/net";
import { AlbumCard, ArtistCard, CardGrid } from "@/components/library/Cards";
import { MixCard } from "@/components/library/Mixes";
import { MissingReleasesSection } from "@/components/discover/MissingReleases";
import { DiscoverSongsSection } from "@/components/discover/DiscoverSongs";
import { ReasonList } from "@/components/library/Reasons";
import { IconButton } from "@/components/ui/Button";
import { ArtistImage, Empty, ErrorState, HScroll, Loading, PageHeader, Section } from "@/components/ui/Misc";

export function DiscoverPage() {
  const offline = useOffline();
  const [seed, setSeed] = useState(() => Math.floor(Math.random() * 2 ** 31));
  const mixes = useQuery({ queryKey: qk.mixes, queryFn: api.recommendations.mixes, enabled: !offline });
  const artists = useQuery({ queryKey: qk.recArtists, queryFn: api.recommendations.artists, enabled: !offline, staleTime: 30 * 60_000 });
  const unplayed = useQuery({
    queryKey: qk.albums({ discover: "unplayed", seed }),
    queryFn: () => api.albums.list({ q: "plays:0", sort: "random", seed, limit: 12 }),
    enabled: !offline,
  });
  const forgotten = useQuery({
    queryKey: qk.albums({ discover: "forgotten", seed }),
    queryFn: () => api.albums.list({ q: "rating:>=7 played:>1y", sort: "random", seed, limit: 12 }),
    enabled: !offline,
  });

  if (offline) return <Empty icon={<Compass className="size-10" />} title="Discover needs a connection" />;
  if (mixes.isPending) return <Loading />;
  if (mixes.isError) return <ErrorState error={mixes.error} retry={() => void mixes.refetch()} />;

  const inLib = (artists.data ?? []).filter((a) => a.artist);
  const notInLib = (artists.data ?? []).filter((a) => !a.artist);

  return (
    <div>
      <PageHeader title="Discover" subtitle="Recommendations from your listening, ratings, tags and genre profile — each one explains itself." />
      <MissingReleasesSection />
      <DiscoverSongsSection list="missing" title="Popular songs you don't have" subtitle="Best-known songs by the artists you play most" />
      {notInLib.length > 0 && (
        <Section title="Artists new to you" subtitle="Similar to the artists you play, not in your library">
          <HScroll>
            {notInLib.map((a) => (
              <div key={a.name} className="w-40 shrink-0">
                <RecommendedArtist a={a} />
              </div>
            ))}
          </HScroll>
        </Section>
      )}
      <DiscoverSongsSection list="new" title="Songs new to you" subtitle="A song by each of those artists" />
      {mixes.data.length > 0 && (
        <Section title="Your mixes">
          <CardGrid>
            {mixes.data.map((m) => (
              <MixCard key={m.id} mix={m} />
            ))}
          </CardGrid>
        </Section>
      )}
      {inLib.length > 0 && (
        <Section title="From your library" subtitle="Artists you have but rarely play">
          <CardGrid size="sm">
            {inLib.slice(0, 16).map((a) => (
              <ArtistCard key={a.artist!.id} artist={a.artist!} subtitle={a.reasons[0]?.label} />
            ))}
          </CardGrid>
        </Section>
      )}
      {(unplayed.data?.items.length ?? 0) > 0 && (
        <Section
          title="Never played"
          action={
            <IconButton label="Reshuffle" onClick={() => setSeed(Math.floor(Math.random() * 2 ** 31))}>
              <Dices className="size-4" />
            </IconButton>
          }
        >
          <CardGrid>
            {unplayed.data!.items.map((a) => (
              <AlbumCard key={a.id} album={a} />
            ))}
          </CardGrid>
        </Section>
      )}
      {(forgotten.data?.items.length ?? 0) > 0 && (
        <Section title="Loved, then forgotten" subtitle="Rated highly, not played for over a year">
          <CardGrid>
            {forgotten.data!.items.map((a) => (
              <AlbumCard key={a.id} album={a} />
            ))}
          </CardGrid>
        </Section>
      )}
    </div>
  );
}

function RecommendedArtist({ a }: { a: SimilarArtist }) {
  const [why, setWhy] = useState(false);
  return (
    <div className="min-w-0 text-center">
      <Link to={`/search?tab=remote&q=${encodeURIComponent(a.name)}`} className="group block">
        <ArtistImage url={a.image_url} name={a.name} className="w-full transition group-hover:brightness-75" />
        <div dir="auto" className="mt-2 truncate text-sm font-semibold group-hover:underline">
          {a.name}
        </div>
      </Link>
      <button type="button" className="inline-flex items-center gap-1 text-xs text-muted hover:text-white" onClick={() => setWhy(!why)} aria-expanded={why}>
        <Globe className="size-3" /> {Math.round(a.score * 100)}% · why?
      </button>
      {why && (
        <div className="mt-2 text-left">
          <ReasonList reasons={a.reasons} compact />
        </div>
      )}
    </div>
  );
}
