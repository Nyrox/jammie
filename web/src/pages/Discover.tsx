import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { openArtistByName } from "@/components/remote/RemoteItems";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Compass, Globe } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { SimilarArtist } from "@/api/types";
import { useOffline } from "@/stores/net";
import { AlbumCard, CardGrid } from "@/components/library/Cards";
import { Button } from "@/components/ui/Button";
import { MixCard } from "@/components/library/Mixes";
import { MissingSection } from "@/components/discover/MissingReleases";
import { NewSongsSection } from "@/components/discover/DiscoverSongs";
import { ReasonList } from "@/components/library/Reasons";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { notInterestedArtistItems } from "@/lib/notInterested";
import { ArtistImage, Empty, ErrorState, HScroll, Loading, PageHeader, Section } from "@/components/ui/Misc";

const ARTIST_PAGE = 24;

export function DiscoverPage() {
  const offline = useOffline();
  const [seed] = useState(() => Math.floor(Math.random() * 2 ** 31));
  const mixes = useQuery({ queryKey: qk.mixes, queryFn: api.recommendations.mixes, enabled: !offline });
  const artists = useInfiniteQuery({
    queryKey: qk.recArtists,
    queryFn: ({ pageParam }) => api.recommendations.artists({ limit: ARTIST_PAGE, offset: pageParam }),
    initialPageParam: 0,
    getNextPageParam: (last, all) => (last.length < ARTIST_PAGE ? undefined : all.length * ARTIST_PAGE),
    enabled: !offline,
    staleTime: 30 * 60_000,
  });
  const forgotten = useQuery({
    queryKey: qk.albums({ discover: "forgotten", seed }),
    queryFn: () => api.albums.list({ q: "rating:>=7 played:>1y", sort: "random", seed, limit: 12 }),
    enabled: !offline,
  });

  if (offline) return <Empty icon={<Compass className="size-10" />} title="Discover needs a connection" />;
  if (mixes.isPending) return <Loading />;
  if (mixes.isError) return <ErrorState error={mixes.error} retry={() => void mixes.refetch()} />;

  const notInLib = (artists.data?.pages.flat() ?? []).filter((a) => !a.artist);

  return (
    <div>
      <PageHeader title="Discover" />
      <MissingSection />
      {notInLib.length > 0 && (
        <Section title="Artists new to you" collapseKey="discover-new-artists">
          <HScroll>
            {notInLib.map((a) => (
              <div key={a.name} className="w-40 shrink-0">
                <RecommendedArtist a={a} />
              </div>
            ))}
            {artists.hasNextPage && (
              <div className="flex w-40 shrink-0 items-start">
                <Button variant="ghost" className="aspect-square w-full rounded-full" loading={artists.isFetchingNextPage} onClick={() => void artists.fetchNextPage()}>
                  Show more
                </Button>
              </div>
            )}
          </HScroll>
        </Section>
      )}
      <NewSongsSection />
      {mixes.data.length > 0 && (
        <Section title="Your mixes" collapseKey="discover-mixes">
          <CardGrid>
            {mixes.data.map((m) => (
              <MixCard key={m.id} mix={m} />
            ))}
          </CardGrid>
        </Section>
      )}
      {(forgotten.data?.items.length ?? 0) > 0 && (
        <Section title="Loved, then forgotten" tip="Rated 7 or more, not played for over a year" collapseKey="discover-forgotten">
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
  const navigate = useNavigate();
  return (
    <div className="min-w-0 text-center" onContextMenu={(e) => openMenuAt(e, notInterestedArtistItems(a.name), a.name)}>
      <Link
        to={`/search?tab=remote&q=${encodeURIComponent(a.name)}`}
        className="group block"
        onClick={(e) => {
          if (e.ctrlKey || e.metaKey || e.shiftKey || e.button !== 0) return;
          e.preventDefault();
          void openArtistByName(undefined, a.name, navigate);
        }}
      >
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
