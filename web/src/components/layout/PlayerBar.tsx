import { useRef, useState } from "react";
import { acquire } from "@/components/remote/acquire";
import { RemoteArtistLinks } from "@/components/remote/RemoteItems";
import { Link } from "react-router";
import {
  ChevronUp,
  Infinity as InfinityIcon,
  ListMusic,
  Loader2,
  MicVocal,
  MonitorSpeaker,
  Pause,
  Play,
  Repeat,
  Shuffle,
  SkipBack,
  SkipForward,
  Sparkles,
  Volume1,
  Volume2,
  VolumeX,
} from "lucide-react";
import { formatDuration, providerLabel } from "@/lib/format";
import { cn } from "@/lib/utils";
import { setLoved } from "@/offline/actions";
import { entryInfo, usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { useRadio } from "@/stores/radio";
import { useSessions } from "@/stores/sessions";
import { useAuth } from "@/stores/auth";
import { useUi } from "@/stores/ui";
import { Cover, LoveButton } from "@/components/ui/Misc";
import { IconButton } from "@/components/ui/Button";
import { Slider } from "@/components/ui/Inputs";
import { ReasonList } from "@/components/library/Reasons";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { useMenus } from "@/components/menus/menus";
import { useDismiss } from "@/components/ui/hooks";

export function SeekBar({ className }: { className?: string }) {
  const pos = usePlayer((s) => s.positionMs);
  const dur = usePlayer((s) => s.durationMs);
  const seekTo = usePlayer((s) => s.seekTo);
  const [drag, setDrag] = useState<number | null>(null);
  const shown = drag ?? pos;
  return (
    <div className={cn("flex w-full items-center gap-2 text-[11px] text-muted tabular-nums", className)}>
      <span className="w-10 text-right">{formatDuration(shown)}</span>
      <Slider
        label="Seek"
        value={dur ? Math.min(shown, dur) : 0}
        min={0}
        max={dur || 1}
        step={1000}
        onChange={(v) => setDrag(v)}
        onCommit={(v) => {
          seekTo(v);
          setDrag(null);
        }}
      />
      <span className="w-10">{formatDuration(dur)}</span>
    </div>
  );
}

export function TransportControls({ big }: { big?: boolean }) {
  const playing = usePlayer((s) => s.playing);
  const buffering = usePlayer((s) => s.buffering);
  const shuffle = usePlayer((s) => s.queue.shuffle);
  const repeat = usePlayer((s) => s.queue.repeat);
  const p = usePlayer.getState;
  const hasTrack = usePlayer((s) => s.queue.index >= 0);
  return (
    <div className={cn("flex items-center justify-center", big ? "gap-5" : "gap-2")}>
      <IconButton label={shuffle ? "Shuffle on" : "Shuffle off"} active={shuffle} onClick={() => p().toggleShuffle()}>
        <Shuffle className="size-4" />
      </IconButton>
      <IconButton label="Previous" onClick={() => p().previous()} disabled={!hasTrack}>
        <SkipBack className={cn(big ? "size-6" : "size-5", "fill-current")} />
      </IconButton>
      <button
        type="button"
        aria-label={playing ? "Pause" : "Play"}
        disabled={!hasTrack}
        onClick={() => p().toggle()}
        className={cn(
          "flex items-center justify-center rounded-full bg-white text-black transition hover:scale-105 disabled:opacity-40",
          big ? "size-16" : "size-9",
        )}
      >
        {buffering && playing ? (
          <Loader2 className={cn(big ? "size-7" : "size-4", "animate-spin")} />
        ) : playing ? (
          <Pause className={cn(big ? "size-7" : "size-4", "fill-current")} />
        ) : (
          <Play className={cn(big ? "size-7" : "size-4", "ml-0.5 fill-current")} />
        )}
      </button>
      <IconButton label="Next" onClick={() => p().next()} disabled={!hasTrack}>
        <SkipForward className={cn(big ? "size-6" : "size-5", "fill-current")} />
      </IconButton>
      <IconButton
        label={repeat === "off" ? "Repeat off" : repeat === "all" ? "Repeat all" : "Endless: keeps adding similar tracks"}
        active={repeat !== "off"}
        onClick={() => p().cycleRepeat()}
      >
        {repeat === "endless" ? <InfinityIcon className="size-4" /> : <Repeat className="size-4" />}
      </IconButton>
    </div>
  );
}

export function VolumeControl() {
  const volume = usePlayer((s) => s.volume);
  const muted = usePlayer((s) => s.muted);
  const p = usePlayer.getState;
  const Icon = muted || volume === 0 ? VolumeX : volume < 0.5 ? Volume1 : Volume2;
  return (
    <div className="flex w-36 items-center gap-1">
      <IconButton label={muted ? "Unmute" : "Mute"} onClick={() => p().toggleMute()}>
        <Icon className="size-4" />
      </IconButton>
      <Slider label="Volume" value={muted ? 0 : volume} onChange={(v) => p().setVolume(v)} />
    </div>
  );
}

/** "Why is this playing?" for radio tracks. */
export function WhyThisTrack({ trackKey }: { trackKey: string | null }) {
  const rt = useRadio((s) => (trackKey ? s.reasons[trackKey] : undefined));
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(ref, open, () => setOpen(false));
  if (!rt) return null;
  return (
    <div className="relative" ref={ref}>
      <IconButton label="Why this song?" active={open} onClick={() => setOpen(!open)}>
        <Sparkles className="size-4" />
      </IconButton>
      {open && (
        <div className="absolute right-0 bottom-11 z-40 w-80 rounded-xl border border-line bg-surface-2 p-3 shadow-2xl">
          <div className="mb-2 flex items-center justify-between text-xs text-muted">
            <span>Radio score</span>
            <span className="font-mono text-white">{rt.score.toFixed(3)}</span>
          </div>
          <ReasonList reasons={rt.reasons} />
        </div>
      )}
    </div>
  );
}

export function PlayerBar() {
  const entry = usePlayer((s) => Q.current(s.queue));
  const tracks = usePlayer((s) => s.tracks);
  const info = entryInfo(entry, tracks);
  const track = entry?.track_id ? tracks[entry.track_id] : undefined;
  const ui = useUi();
  const myId = useAuth((s) => s.me?.device.id);
  const otherPlaying = useSessions((s) =>
    Object.values(s.sessions).find((x) => x.device_id !== myId && x.online && x.state?.playing),
  );
  const key = entry?.track_id ?? (entry?.remote ? `${entry.remote.provider}:${entry.remote.id}` : null);
  const menus = useMenus();
  const onMenu = (e: React.MouseEvent) => {
    if (track) menus.track(e, [track], [], { playback: false });
    else if (entry?.remote) {
      const r = entry.remote;
      menus.remote(e, [r], r.library_track_id ? undefined : () => void acquire(r.provider, "track", r.id, r.title), { playback: false });
    }
  };

  return (
    <footer className={cn("relative z-30 border-t border-line bg-surface/95 backdrop-blur", !entry && !otherPlaying && "max-lg:hidden")}>
      {/* Mobile progress line */}
      <MobileProgress />
      <div className="flex h-[72px] items-center gap-3 px-3 md:h-20 md:px-4">
        {/* Left: now playing */}
        <div className="flex min-w-0 flex-1 items-center gap-3 md:w-[30%] md:flex-none" onContextMenu={info ? onMenu : undefined}>
          {info ? (
            <>
              <button
                type="button"
                aria-label="Open now playing"
                onClick={() => ui.setNowPlaying(true)}
                className="group relative shrink-0"
              >
                <Cover hash={info.cover} url={info.coverUrl} alt={info.album ?? info.title} size={128} className="size-12 md:size-14" rounded="rounded-md" />
                <span className="absolute inset-0 hidden items-center justify-center rounded-md bg-black/50 group-hover:flex">
                  <ChevronUp className="size-5" />
                </span>
              </button>
              <div className="min-w-0">
                {info.albumId ? (
                  <Link to={`/albums/${info.albumId}`} dir="auto" className="block truncate text-sm font-semibold hover:underline">
                    {info.title}
                  </Link>
                ) : (
                  <span dir="auto" className="block truncate text-sm font-semibold">
                    {info.title}
                  </span>
                )}
                <div className="truncate text-xs text-muted">
                  {entry?.remote && !track ? <RemoteArtistLinks t={entry.remote} /> : <ArtistLinks artists={track?.artists} fallback={info.artist} />}
                  {entry?.remote && <span className="ml-1.5 text-fuchsia-300">· {providerLabel(entry.remote.provider)}</span>}
                </div>
              </div>
              {track && (
                <span className="hidden md:block">
                  <LoveButton loved={track.loved} onChange={(v) => void setLoved("track", track.id, v)} size="sm" />
                </span>
              )}
            </>
          ) : (
            <span className="text-sm text-muted">Nothing playing</span>
          )}
        </div>

        {/* Center: transport */}
        <div className="hidden flex-1 flex-col items-center gap-1 md:flex">
          <TransportControls />
          <SeekBar className="max-w-xl" />
        </div>

        {/* Right */}
        <div className="flex items-center justify-end gap-1 md:w-[30%]">
          <MobilePlayButton />
          <span className="hidden items-center gap-1 md:flex">
            <WhyThisTrack trackKey={key} />
            <IconButton
              label="Devices"
              data-devices-toggle
              aria-expanded={ui.devicesOpen}
              active={ui.devicesOpen || !!otherPlaying}
              onClick={() => ui.setDevicesOpen(!ui.devicesOpen)}
            >
              <MonitorSpeaker className="size-4" />
            </IconButton>
            <IconButton
              label="Lyrics"
              active={ui.nowPlayingOpen && ui.nowPlayingTab === "lyrics"}
              disabled={!entry}
              onClick={() => {
                const open = ui.nowPlayingOpen && ui.nowPlayingTab === "lyrics";
                ui.setNowPlayingTab("lyrics");
                ui.setNowPlaying(!open);
              }}
            >
              <MicVocal className="size-4" />
            </IconButton>
            <IconButton label="Queue" aria-pressed={ui.queueOpen} active={ui.queueOpen} onClick={() => ui.toggleQueue()}>
              <ListMusic className="size-4" />
            </IconButton>
            <VolumeControl />
          </span>
        </div>
      </div>
      {otherPlaying && !entry && (
        <div className="bg-accent/90 px-4 py-1 text-center text-xs text-accent-fg">
          Playing on {otherPlaying.device_name}
          {otherPlaying.now_playing ? ` — ${otherPlaying.now_playing.title}` : ""}
        </div>
      )}
    </footer>
  );
}

function MobilePlayButton() {
  const playing = usePlayer((s) => s.playing);
  const has = usePlayer((s) => s.queue.index >= 0);
  return (
    <span className="flex items-center gap-1 md:hidden">
      <IconButton label={playing ? "Pause" : "Play"} disabled={!has} onClick={() => usePlayer.getState().toggle()} size="lg">
        {playing ? <Pause className="size-6 fill-current" /> : <Play className="size-6 fill-current" />}
      </IconButton>
      <IconButton label="Next" disabled={!has} onClick={() => usePlayer.getState().next()}>
        <SkipForward className="size-5 fill-current" />
      </IconButton>
    </span>
  );
}

function MobileProgress() {
  const pos = usePlayer((s) => s.positionMs);
  const dur = usePlayer((s) => s.durationMs);
  return (
    <div className="absolute top-0 right-0 left-0 h-0.5 bg-white/10 md:hidden">
      <div className="h-full bg-accent" style={{ width: dur ? `${(pos / dur) * 100}%` : 0 }} />
    </div>
  );
}
