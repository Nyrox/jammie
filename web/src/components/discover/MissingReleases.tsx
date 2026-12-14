import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { useUi } from "@/stores/ui";
import { Button } from "@/components/ui/Button";
import { Section, Tabs } from "@/components/ui/Misc";
import { DiscographyItem } from "@/components/remote/DiscographyItem";
import { PlayAllButton, SongList, songTracks, usePagedSongs } from "./DiscoverSongs";

/** Discover: tracks and releases by your artists that you don't have, most popular first. */
export function MissingSection() {
  const view = useUi((s) => s.discoverMissing);
  const [shown, setShown] = useState(24);
  const releases = useQuery({
    queryKey: qk.missing,
    queryFn: () => api.recommendations.missing(300),
    staleTime: 60_000,
    // Discographies arrive in the background: look again while they do.
    refetchInterval: (query) => {
      const d = query.state.data;
      return d && d.artists_checked < d.artists_total ? 60_000 : false;
    },
  });
  const songs = usePagedSongs("missing");
  const r = releases.data;
  const nSongs = songs.data?.songs.length ?? 0;
  if (!r && !songs.data) return null;
  if ((r?.releases.length ?? 0) === 0 && nSongs === 0 && !songs.data?.pending) return null;
  const checking = r && r.artists_checked < r.artists_total ? `Checked ${r.artists_checked} of ${r.artists_total} artists so far` : undefined;
  return (
    <Section
      title="Missing from your artists"
      tip={checking}
      collapseKey="discover-missing"
      action={view === "tracks" ? <PlayAllButton tracks={songTracks(songs.data)} /> : undefined}
    >
      <Tabs
        className="mb-3"
        value={view}
        onChange={(v) => {
          useUi.getState().setDiscoverMissing(v);
          setShown(24);
        }}
        tabs={[
          { value: "tracks", label: "Tracks", count: nSongs },
          { value: "albums", label: "Albums", count: r?.releases.length ?? 0 },
        ]}
      />
      {view === "tracks" ? (
        <SongList songs={songs} />
      ) : (
        <>
          <div className="grid grid-cols-1 gap-2 md:grid-cols-2 2xl:grid-cols-3">
            {(r?.releases ?? []).slice(0, shown).map((x) => (
              <DiscographyItem key={x.entry.id} e={x.entry} artistId={x.artist.id ?? ""} artistName={x.artist.name} showArtist />
            ))}
          </div>
          {(r?.releases.length ?? 0) > shown && (
            <div className="mt-3">
              <Button size="sm" variant="ghost" onClick={() => setShown(shown + 48)}>
                Show more
              </Button>
            </div>
          )}
        </>
      )}
    </Section>
  );
}
