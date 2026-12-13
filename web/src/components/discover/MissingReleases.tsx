import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { MissingRelease } from "@/api/types";
import { Button } from "@/components/ui/Button";
import { Section, Tabs } from "@/components/ui/Misc";
import { DiscographyItem } from "@/components/remote/DiscographyItem";

type Kind = "all" | "album" | "ep" | "single" | "other";

const kindOf = (r: MissingRelease): Exclude<Kind, "all"> => {
  const t = r.entry.album_type;
  return t === "album" || t === "ep" || t === "single" ? t : "other";
};

/** Discover: releases by your artists that you don't have (all types, filterable). */
export function MissingReleasesSection() {
  const [kind, setKind] = useState<Kind>("all");
  const [shown, setShown] = useState(24);
  const q = useQuery({
    queryKey: qk.missing,
    queryFn: () => api.recommendations.missing(300),
    staleTime: 60_000,
    // Discographies arrive in the background: look again while they do.
    refetchInterval: (query) => {
      const d = query.state.data;
      return d && d.artists_checked < d.artists_total ? 60_000 : false;
    },
  });
  const counts = useMemo(() => {
    const c: Record<Kind, number> = { all: 0, album: 0, ep: 0, single: 0, other: 0 };
    for (const r of q.data?.releases ?? []) {
      c.all += 1;
      c[kindOf(r)] += 1;
    }
    return c;
  }, [q.data]);
  if (!q.data) return null;
  const { releases, artists_checked: checked, artists_total: total } = q.data;
  const list = releases.filter((r) => kind === "all" || kindOf(r) === kind);
  const progress = checked < total ? `Checked ${checked} of ${total} artists so far; the rest are looked up in the background.` : undefined;
  if (releases.length === 0 && !progress) return null;
  return (
    <Section title="Missing from your artists" subtitle={progress ?? "Releases by artists in your library that you don't have yet"}>
      {releases.length > 0 && (
        <Tabs
          className="mb-3"
          value={kind}
          onChange={(k) => {
            setKind(k);
            setShown(24);
          }}
          tabs={[
            { value: "all", label: "All", count: counts.all },
            { value: "album", label: "Albums", count: counts.album },
            { value: "ep", label: "EPs", count: counts.ep },
            { value: "single", label: "Singles", count: counts.single },
            { value: "other", label: "Other", count: counts.other },
          ]}
        />
      )}
      <div className="grid grid-cols-1 gap-2 md:grid-cols-2 2xl:grid-cols-3">
        {list.slice(0, shown).map((r) => (
          <DiscographyItem key={r.entry.id} e={r.entry} artistId={r.artist.id ?? ""} artistName={r.artist.name} showArtist />
        ))}
      </div>
      {list.length > shown && (
        <div className="mt-3">
          <Button size="sm" variant="ghost" onClick={() => setShown(shown + 48)}>
            Show more ({list.length - shown})
          </Button>
        </div>
      )}
    </Section>
  );
}
