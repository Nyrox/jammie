import { ProviderBadge } from "@/components/library/Badges";
import { useEffect, useRef } from "react";
import { acquire } from "@/components/remote/acquire";
import { RemoteAlbumLink, RemoteArtistLinks } from "@/components/remote/RemoteItems";
import { useBackClose } from "@/lib/backStack";
import { Link, useLocation } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ListMusic, MonitorSpeaker, MoreHorizontal, Radio as RadioIcon } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { artUrl, remoteArtUrl } from "@/api/urls";
import { providerLabel } from "@/lib/format";
import { startRadio } from "@/lib/playback";
import { setLoved, setRating } from "@/offline/actions";
import { entryInfo, usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { useRadio } from "@/stores/radio";
import { useUi } from "@/stores/ui";
import { useOffline } from "@/stores/net";
import { Cover, LoveButton, Rating, Tabs } from "@/components/ui/Misc";
import { IconButton } from "@/components/ui/Button";
import { useMenus } from "@/components/menus/menus";
import { ReasonList } from "@/components/library/Reasons";
import { QualityBadge, qualityTitle } from "@/components/library/Badges";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { GenreChips } from "@/components/library/Meta";
import { SeekBar, TransportControls, VolumeControl } from "./PlayerBar";
import { QueuePanel } from "./QueuePanel";
import { LyricsView } from "./Lyrics";

export function NowPlaying() {
  const open = useUi((s) => s.nowPlayingOpen);
  useBackClose(open, () => useUi.getState().setNowPlaying(false));
  const entry = usePlayer((s) => Q.current(s.queue));
  const tracks = usePlayer((s) => s.tracks);
  const info = entryInfo(entry, tracks);
  const track = entry?.track_id ? tracks[entry.track_id] : undefined;
  // An online song the library has (matched) links to the library's copy.
  const lib = track ?? (entry?.remote?.library_track_id ? tracks[entry.remote.library_track_id] : undefined);
  const offline = useOffline();
  const tab = useUi((s) => s.nowPlayingTab);
  const setTab = useUi.getState().setNowPlayingTab;
  const key = entry?.track_id ?? (entry?.remote ? `${entry.remote.provider}:${entry.remote.id}` : "");
  const reason = useRadio((s) => s.reasons[key]);
  const menus = useMenus();
  // Any navigation (links, "Go to album" in a menu, back button) should reveal the new page
  // instead of happening invisibly behind this overlay.
  const { pathname } = useLocation();
  const lastPath = useRef(pathname);
  useEffect(() => {
    if (lastPath.current !== pathname) useUi.getState().setNowPlaying(false);
    lastPath.current = pathname;
  }, [pathname]);
  const { data: detail } = useQuery({
    queryKey: qk.track(track?.id ?? ""),
    queryFn: () => api.tracks.get(track!.id),
    enabled: open && !!track && !offline,
  });
  if (!open) return null;
  const close = () => useUi.getState().setNowPlaying(false);
  // Menu actions that navigate should reveal the page behind the overlay.
  const onMenu = (e: React.MouseEvent) => {
    if (track) menus.track(e, [track], [], { playback: false });
    else if (entry?.remote) {
      const r = entry.remote;
      menus.remote(e, [r], r.library_track_id ? undefined : () => void acquire(r.provider, "track", r.id, r.title), { playback: false });
    }
  };
  const bg = info?.cover ? artUrl(info.cover, 512) : info?.coverUrl ? remoteArtUrl(info.coverUrl) : null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Now playing"
      className="fixed inset-0 z-40 flex flex-col overflow-hidden bg-bg"
      onKeyDown={(e) => e.key === "Escape" && close()}
    >
      {bg && (
        <div
          aria-hidden
          className="absolute inset-0 scale-125 bg-cover bg-center opacity-40 blur-3xl"
          style={{ backgroundImage: `url("${bg}")` }}
        />
      )}
      <div aria-hidden className="absolute inset-0" style={{ background: "linear-gradient(180deg, color-mix(in oklab, var(--jm-accent) 15%, transparent), color-mix(in oklab, var(--jm-accent) 7%, transparent)), linear-gradient(180deg, #0b0b10b8, #0b0b10cc)" }} />
      <div className="relative flex items-center gap-2 px-4 pt-[max(env(safe-area-inset-top),12px)] pb-2">
        <IconButton label="Close now playing" onClick={close} autoFocus className="text-white!">
          <ChevronDown className="size-6" />
        </IconButton>
        <div className="flex-1 text-center text-xs tracking-widest text-white/75 uppercase">Now playing</div>
        <IconButton label="Devices" data-devices-toggle className="text-white!" onClick={() => useUi.getState().setDevicesOpen(!useUi.getState().devicesOpen)}>
          <MonitorSpeaker className="size-5" />
        </IconButton>
        {(track || entry?.remote) && (
          <IconButton label="More actions" onClick={onMenu} className="text-white!">
            <MoreHorizontal className="size-5" />
          </IconButton>
        )}
      </div>

      <div className="relative flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-6 pb-8 lg:flex-row lg:items-center-safe lg:gap-12 lg:px-16">
        <div className="flex flex-col items-center lg:w-1/2" onContextMenu={info ? onMenu : undefined}>
          <Cover
            hash={info?.cover}
            url={info?.coverUrl}
            alt={info?.album ?? info?.title ?? ""}
            size={1024}
            className="w-full max-w-[min(70vh,520px)] shadow-2xl shadow-black/60"
            rounded="rounded-2xl"
          />
          <div className="mt-6 w-full max-w-[520px]">
            <div className="flex items-start gap-3">
              <div className="min-w-0 flex-1">
                <h2 dir="auto" className="truncate text-2xl font-bold">
                  {info?.title ?? "Nothing playing"}
                </h2>
                <div className="truncate text-white/70">
                  {entry?.remote && !lib ? (
                    <RemoteArtistLinks t={entry.remote} />
                  ) : (
                    <ArtistLinks artists={lib?.artists} fallback={info?.artist} linkClassName="hover:text-white hover:underline" onNavigate={close} />
                  )}
                </div>
                {info?.album && (
                  <div className="truncate text-sm text-white/50">
                    {entry?.remote && !lib ? (
                      <RemoteAlbumLink t={entry.remote} onNavigate={close} />
                    ) : info.albumId ? (
                      <Link to={`/albums/${info.albumId}`} onClick={close} dir="auto" className="hover:underline">
                        {info.album}
                      </Link>
                    ) : (
                      <span dir="auto">{info.album}</span>
                    )}
                  </div>
                )}
              </div>
              {track && <LoveButton loved={track.loved} onChange={(v) => void setLoved("track", track.id, v)} />}
            </div>
            <SeekBar className="mt-4" />
            <div className="mt-3">
              <TransportControls big />
            </div>
            <div className="mt-4 flex items-center justify-between">
              {track ? <Rating value={track.rating} onChange={(v) => void setRating("track", track.id, v)} /> : <span />}
              <div className="hidden sm:block">
                <VolumeControl />
              </div>
              {track ? (
                <IconButton label="Start radio" onClick={() => void startRadio([{ kind: "track", id: track.id }], {}, track.title, track)}>
                  <RadioIcon className="size-5" />
                </IconButton>
              ) : entry?.remote ? (
                <IconButton
                  label="Start radio"
                  onClick={() => void startRadio([], { similar_to: [{ title: entry.remote!.title, artist: entry.remote!.artist }] }, entry.remote!.title, entry.remote!)}
                >
                  <RadioIcon className="size-5" />
                </IconButton>
              ) : null}
            </div>
          </div>
        </div>

        <div className="flex min-h-[320px] flex-col rounded-2xl bg-black/25 p-4 backdrop-blur lg:h-[min(70vh,100%)] lg:w-1/2">
          <Tabs
            value={tab}
            onChange={setTab}
            tabs={[
              { value: "info", label: "Details" },
              { value: "lyrics", label: "Lyrics" },
              { value: "queue", label: <span className="inline-flex items-center gap-1"><ListMusic className="size-3.5" />Queue</span> },
              ...(reason ? [{ value: "why" as const, label: "Why this song?" }] : []),
            ]}
          />
          <div className="mt-4 min-h-0 flex-1 overflow-y-auto">
            {tab === "info" && (
              <div className="space-y-3 text-sm">
                {track && (
                  <div className="flex flex-wrap items-center gap-2">
                    <QualityBadge q={track.quality} />
                    <span className="text-muted">{qualityTitle(track.quality)}</span>
                    {track.gain_db !== null && <span className="text-muted">· gain {track.gain_db.toFixed(1)} dB</span>}
                  </div>
                )}
                {detail && (
                  <>
                    {detail.genres.length > 0 && (
                      <div className="flex flex-wrap items-center gap-1.5" onClickCapture={close}>
                        <span className="text-muted">Genres</span>
                        <GenreChips genres={detail.genres} />
                      </div>
                    )}
                    <p>
                      <span className="text-muted">Plays: </span>
                      {detail.stats.play_count}
                    </p>
                    <p className="flex flex-wrap items-center gap-1.5">
                      <span className="text-muted">Sources</span>
                      {detail.sources.map((s) => (
                        <ProviderBadge key={s.id} provider={s.origin} />
                      ))}
                    </p>
                    {detail.other_appearances.length > 0 && (
                      <div>
                        <p className="text-muted">Also appears on</p>
                        <ul className="mt-1 space-y-1">
                          {detail.other_appearances.map((t) => (
                            <li key={t.id}>
                              <Link to={`/albums/${t.album_id}`} onClick={close} dir="auto" className="hover:underline">
                                {t.album_title}
                              </Link>
                            </li>
                          ))}
                        </ul>
                      </div>
                    )}
                  </>
                )}
                {entry?.remote && (
                  <p className="flex items-center gap-1.5">
                    <span className="text-muted">Source</span>
                    <a href={entry.remote.url} target="_blank" rel="noreferrer" title={`Open on ${providerLabel(entry.remote.provider)}`} className="inline-flex hover:brightness-125">
                      <ProviderBadge provider={entry.remote.provider} />
                    </a>
                  </p>
                )}
              </div>
            )}
            {tab === "lyrics" && <LyricsView entry={entry} track={track} />}
            {tab === "queue" && <QueuePanel embedded />}
            {tab === "why" && reason && (
              <div>
                <p className="mb-3 text-sm text-muted" title="The sum of the contributions below">
                  Score <span className="font-mono text-white">{reason.score.toFixed(3)}</span>
                </p>
                <ReasonList reasons={reason.reasons} />
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
