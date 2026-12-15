import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, ListPlus, MoreHorizontal, Play, Plus, Radio as RadioIcon, RotateCcw, Save, Search, Sparkles, X } from "lucide-react";
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { RadioPreset, RadioRequest, RadioResponse, RadioTrack, RadioWeights, Seed, SeedKind, Suggestion } from "@/api/types";
import { formatDuration } from "@/lib/format";
import { playRadioResponse, startRadio } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useRadio } from "@/stores/radio";
import { useUi } from "@/stores/ui";
import { createPlaylist } from "@/offline/actions";
import { ExplainPanel, FEATURE_LABELS, ReasonList, ScoreBar } from "@/components/library/Reasons";
import { ProviderBadge } from "@/components/library/Badges";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { useMenus } from "@/components/menus/menus";
import { notInterestedSongItems } from "@/lib/notInterested";
import { fromInteractive, isCoarsePointer, useDismiss } from "@/components/ui/hooks";
import { Button, IconButton } from "@/components/ui/Button";
import { Field, Select, Slider, TextInput } from "@/components/ui/Inputs";
import { ArtistImage, Chip, Cover, Empty, PageHeader } from "@/components/ui/Misc";

const DEFAULT_WEIGHTS: RadioWeights = {
  genre: 1,
  same_artist: 1,
  similar_artist: 1,
  co_listen: 1,
  tags: 1,
  rating: 1,
  popularity: 1,
  freshness: 1,
  era: 1,
  novelty: 1,
};
const PRESETS: { value: RadioPreset; label: string; help: string }[] = [
  { value: "balanced", label: "Balanced", help: "A bit of everything" },
  { value: "familiar", label: "Familiar", help: "Favourites and what you play most" },
  { value: "discovery", label: "Discovery", help: "Similar artists and things you rarely play" },
  { value: "deep_cuts", label: "Deep cuts", help: "Album tracks and forgotten gems" },
  { value: "genre", label: "Genre first", help: "Only what firmly fits the genre" },
];
const SEEDABLE: SeedKind[] = ["artist", "album", "track", "genre", "tag", "playlist"];

interface SeedChip extends Seed {
  label: string;
  image?: string | null;
}

export function RadioPage() {
  const [params] = useSearchParams();
  const last = useRadio((s) => s.last);
  const [seeds, setSeeds] = useState<SeedChip[]>([]);
  const [preset, setPreset] = useState<RadioPreset>("balanced");
  // Until a preset is picked by hand, genre seeds get "Genre first" and anything else "Balanced".
  const [presetPicked, setPresetPicked] = useState(false);
  const [weights, setWeights] = useState<RadioWeights>(DEFAULT_WEIGHTS);
  const [custom, setCustom] = useState(false);
  const [size, setSize] = useState(50);
  // Share of the radio for music you don't have (0..0.5).
  const [discovery, setDiscovery] = useState(0);
  const [variety, setVariety] = useState(0.3);
  const [avoidHours, setAvoidHours] = useState(6);
  const [maxPerArtist, setMaxPerArtist] = useState(3);
  const [result, setResult] = useState<{ res: RadioResponse; req: RadioRequest } | null>(null);
  const [busy, setBusy] = useState(false);
  const presets = useQuery({ queryKey: qk.presets, queryFn: api.radio.presets, staleTime: Infinity });

  // Seeds from the URL (?seed=artist:ID&label=Name) or a context menu.
  useEffect(() => {
    const seed = params.get("seed");
    const ui = useUi.getState().radioSeed;
    if (seed && seed.includes(":")) {
      const [kind, id] = seed.split(":");
      if (SEEDABLE.includes(kind as SeedKind)) setSeeds([{ kind: kind as SeedKind, id, label: params.get("label") ?? id }]);
    } else if (ui) setSeeds([{ kind: ui.kind, id: ui.id, label: ui.label }]);
  }, [params]);

  const hasGenreSeed = seeds.some((s) => s.kind === "genre");
  useEffect(() => {
    if (!presetPicked) setPreset(hasGenreSeed ? "genre" : "balanced");
  }, [hasGenreSeed, presetPicked]);

  useEffect(() => {
    if (custom) return;
    const w = presets.data?.find((p) => p.preset === preset)?.weights;
    if (w) setWeights(w);
  }, [preset, presets.data, custom]);

  const generate = async () => {
    setBusy(true);
    const req: RadioRequest = {
      seeds: seeds.map(({ kind, id }) => ({ kind, id })),
      size,
      preset,
      ...(custom ? { weights } : {}),
      discovery,
      exclude_track_ids: [],
      avoid_recent_hours: avoidHours,
      max_per_artist: maxPerArtist,
      variety,
    };
    try {
      const res = await api.radio.generate(req);
      setResult({ res, req });
      useRadio.getState().setLast(res, req.seeds, req);
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    if (!result) return;
    try {
      await createPlaylist({
        name: result.res.title,
        kind: "radio",
        radio: result.req,
        track_ids: result.res.tracks.flatMap((t) => (t.track ? [t.track.id] : [])),
      });
      toast.success("Saved as a radio playlist", { description: "Regenerate it any time for fresh picks." });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  const shown = result?.res ?? last;

  return (
    <div>
      <PageHeader
        title="Radio"
      />
      <div className="grid gap-8 xl:grid-cols-[400px_1fr]">
        <div className="space-y-6">
          <div>
            <h2 className="mb-2 text-sm font-semibold text-muted uppercase">Seeds</h2>
            <SeedPicker onAdd={(s) => setSeeds((cur) => (cur.some((x) => x.kind === s.kind && x.id === s.id) ? cur : [...cur, s]))} />
            <div className="mt-2 flex flex-wrap gap-1.5">
              {seeds.map((s) => (
                <Chip key={`${s.kind}:${s.id}`} onRemove={() => setSeeds((cur) => cur.filter((x) => x !== s))}>
                  <span className="text-faint">{s.kind}</span> {s.label}
                </Chip>
              ))}
              {seeds.length === 0 && <p className="text-xs text-muted">No seeds: a radio from your overall listening profile.</p>}
            </div>
          </div>

          <div>
            <h2 className="mb-2 text-sm font-semibold text-muted uppercase">Mood</h2>
            <div className="grid grid-cols-2 gap-2">
              {PRESETS.map((p) => (
                <button
                  key={p.value}
                  type="button"
                  aria-pressed={preset === p.value && !custom}
                  onClick={() => {
                    setPreset(p.value);
                    setPresetPicked(true);
                    setCustom(false);
                  }}
                  className={cn(
                    "rounded-xl border p-3 text-left transition",
                    preset === p.value && !custom ? "border-accent bg-accent-soft" : "border-line hover:bg-white/5",
                  )}
                >
                  <div className="text-sm font-semibold">{p.label}</div>
                  <div className="text-xs text-muted">{p.help}</div>
                </button>
              ))}
            </div>
          </div>

          <div>
            <div className="mb-2 flex items-center gap-2">
              <h2 className="flex-1 text-sm font-semibold text-muted uppercase">Weights {custom && <span className="text-accent normal-case">(custom)</span>}</h2>
              {custom && (
                <IconButton size="sm" label="Reset to preset" onClick={() => setCustom(false)}>
                  <RotateCcw className="size-3.5" />
                </IconButton>
              )}
            </div>
            <div className="space-y-2">
              {(Object.keys(FEATURE_LABELS) as (keyof RadioWeights)[]).map((k) => (
                <div key={k} className="grid grid-cols-[120px_1fr_36px] items-center gap-3" title={FEATURE_LABELS[k].help}>
                  <span className="truncate text-xs">{FEATURE_LABELS[k].label}</span>
                  <Slider
                    label={FEATURE_LABELS[k].label}
                    min={0}
                    max={2}
                    step={0.05}
                    value={weights[k]}
                    onChange={(v) => {
                      setCustom(true);
                      setWeights({ ...weights, [k]: v });
                    }}
                  />
                  <span className="text-right font-mono text-xs text-muted">{weights[k].toFixed(2)}</span>
                </div>
              ))}
            </div>
          </div>

          <div className="grid grid-cols-2 gap-3">
            <Field label="Tracks">
              <Select value={size} onChange={(e) => setSize(Number(e.target.value))}>
                {[25, 50, 100, 200].map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Max per artist">
              <Select value={maxPerArtist} onChange={(e) => setMaxPerArtist(Number(e.target.value))}>
                {[1, 2, 3, 5, 10, 100].map((n) => (
                  <option key={n} value={n}>
                    {n === 100 ? "No limit" : n}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Skip played within">
              <Select value={avoidHours} onChange={(e) => setAvoidHours(Number(e.target.value))}>
                {[0, 1, 6, 24, 72, 168].map((n) => (
                  <option key={n} value={n}>
                    {n === 0 ? "Don't skip" : n < 24 ? `${n} h` : `${n / 24} d`}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label={`Variety ${Math.round(variety * 100)}%`}>
              <Slider label="Variety" value={variety} min={0} max={1} step={0.05} onChange={setVariety} className="mt-3" />
            </Field>
          </div>
          <Field
            label={`Music you don't have: ${Math.round(discovery * 100)}%`}
            hint="Songs by these artists that you're missing, and songs by similar artists new to you, streamed from YouTube, SoundCloud or Bandcamp."
          >
            <Slider label="Music you don't have" value={discovery} min={0} max={0.5} step={0.05} onChange={setDiscovery} className="mt-3" />
          </Field>
          <Button variant="primary" size="lg" className="w-full" icon={<Sparkles className="size-4" />} loading={busy} onClick={() => void generate()}>
            Generate radio
          </Button>
        </div>

        <div className="min-w-0">
          {!shown ? (
            <QuickStart
              seeds={seeds}
              onToggle={(s) =>
                setSeeds((cur) => (cur.some((x) => x.kind === s.kind && x.id === s.id) ? cur.filter((x) => !(x.kind === s.kind && x.id === s.id)) : [...cur, s]))
              }
            />
          ) : (
            <RadioResult res={shown} onSave={result ? () => void save() : undefined} />
          )}
        </div>
      </div>
    </div>
  );
}

/** Before the first radio: one-click seeds from what you play. Click to add as a seed, or play
 *  to start that radio right away. */
function QuickStart({ seeds, onToggle }: { seeds: SeedChip[]; onToggle: (s: SeedChip) => void }) {
  const artists = useQuery({ queryKey: ["radio-quick", "artists"], queryFn: () => api.stats.topArtists({ range: "quarter", limit: 12 }), staleTime: 10 * 60_000 });
  const tracks = useQuery({ queryKey: ["radio-quick", "tracks"], queryFn: () => api.stats.topTracks({ range: "month", limit: 8 }), staleTime: 10 * 60_000 });
  const genres = useQuery({ queryKey: qk.genres, queryFn: api.genres.list, staleTime: 10 * 60_000 });
  const on = (kind: SeedKind, id: string) => seeds.some((x) => x.kind === kind && x.id === id);
  const topGenres = useMemo(() => [...(genres.data ?? [])].sort((a, b) => b.track_count - a.track_count).slice(0, 16), [genres.data]);
  const play = (s: SeedChip) => void startRadio([{ kind: s.kind, id: s.id }], {}, s.label);
  return (
    <div className="space-y-8">
      {(artists.data?.length ?? 0) > 0 && (
        <section>
          <h2 className="mb-3 text-sm font-semibold text-muted uppercase">Your artists</h2>
          <div className="grid grid-cols-3 gap-4 sm:grid-cols-4 lg:grid-cols-6">
            {artists.data!.map(({ artist: a }) => {
              const seed: SeedChip = { kind: "artist", id: a.id, label: a.name };
              return (
                <div key={a.id} className="group relative min-w-0 text-center">
                  <button type="button" aria-pressed={on("artist", a.id)} onClick={() => onToggle(seed)} className="block w-full">
                    <ArtistImage
                      hash={a.image}
                      name={a.name}
                      className={cn("w-full transition group-hover:brightness-75", on("artist", a.id) && "ring-2 ring-accent ring-offset-2 ring-offset-surface-0")}
                    />
                    <div dir="auto" className={cn("mt-2 truncate text-sm font-semibold", on("artist", a.id) && "text-accent")}>
                      {a.name}
                    </div>
                  </button>
                  <PlayOverlay label={`${a.name} radio`} onClick={() => play(seed)} />
                </div>
              );
            })}
          </div>
        </section>
      )}
      {topGenres.length > 0 && (
        <section>
          <h2 className="mb-3 text-sm font-semibold text-muted uppercase">Genres</h2>
          <div className="flex flex-wrap gap-2">
            {topGenres.map((g) => (
              <button
                key={g.id}
                type="button"
                aria-pressed={on("genre", g.id)}
                onClick={() => onToggle({ kind: "genre", id: g.id, label: g.name })}
                className={cn(
                  "rounded-full border px-3.5 py-1.5 text-sm transition",
                  on("genre", g.id) ? "border-accent bg-accent/15 text-accent" : "border-white/10 bg-white/5 hover:bg-white/10",
                )}
              >
                {g.name}
              </button>
            ))}
          </div>
        </section>
      )}
      {(tracks.data?.length ?? 0) > 0 && (
        <section>
          <h2 className="mb-3 text-sm font-semibold text-muted uppercase">Songs on repeat</h2>
          <div className="grid gap-1 sm:grid-cols-2">
            {tracks.data!.map(({ track: t }) => {
              const seed: SeedChip = { kind: "track", id: t.id, label: t.title };
              return (
                <div key={t.id} className={cn("group relative flex items-center gap-3 rounded-md p-1.5 hover:bg-white/5", on("track", t.id) && "bg-accent/10")}>
                  <button type="button" aria-pressed={on("track", t.id)} onClick={() => onToggle(seed)} className="flex min-w-0 flex-1 items-center gap-3 text-left">
                    <Cover hash={t.cover} alt={t.album_title} size={64} className="size-10 shrink-0" rounded="rounded" />
                    <span className="min-w-0">
                      <span dir="auto" className={cn("block truncate text-sm", on("track", t.id) && "text-accent")}>
                        {t.title}
                      </span>
                      <span className="block truncate text-xs text-muted">{t.artist_credit}</span>
                    </span>
                  </button>
                  <IconButton size="sm" label={`${t.title} radio`} onClick={() => play(seed)} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100">
                    <Play className="size-3.5 fill-current" />
                  </IconButton>
                </div>
              );
            })}
          </div>
        </section>
      )}
      {!artists.data?.length && !tracks.data?.length && !topGenres.length && (
        <Empty icon={<RadioIcon className="size-10" />} title="No radio yet" />
      )}
    </div>
  );
}

function PlayOverlay({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className="absolute top-[calc(50%-1.75rem)] left-1/2 flex size-11 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-xl transition group-hover:opacity-100 focus-visible:opacity-100"
    >
      <Play className="ml-0.5 size-4 fill-current" />
    </button>
  );
}

function SeedPicker({ onAdd }: { onAdd: (s: SeedChip) => void }) {
  const [q, setQ] = useState("");
  const [deb, setDeb] = useState("");
  const [open, setOpen] = useState(false);
  const [sel, setSel] = useState(-1);
  const box = useRef<HTMLDivElement>(null);
  useDismiss(box, open, () => setOpen(false));
  useEffect(() => {
    const t = setTimeout(() => setDeb(q.trim()), 200);
    return () => clearTimeout(t);
  }, [q]);
  const r = useQuery({ queryKey: qk.suggest(deb), queryFn: ({ signal }) => api.search.suggest(deb, 10, signal), enabled: deb.length > 1 });
  const items = (r.data ?? []).filter((s): s is Suggestion & { kind: SeedKind } => SEEDABLE.includes(s.kind as SeedKind));
  const shown = open && items.length > 0 && !!q;
  const pick = (s: Suggestion & { kind: SeedKind }) => {
    onAdd({ kind: s.kind, id: s.id, label: s.label, image: s.image });
    setQ("");
    setSel(-1);
  };
  return (
    <div className="relative" ref={box}>
      <TextInput
        icon={<Search className="size-4" />}
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          setOpen(true);
          setSel(-1);
        }}
        onFocus={() => setOpen(true)}
        onKeyDown={(e) => {
          if (!shown) return;
          if (e.key === "ArrowDown") {
            e.preventDefault();
            setSel((i) => Math.min(items.length - 1, i + 1));
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setSel((i) => Math.max(-1, i - 1));
          } else if (e.key === "Enter") {
            e.preventDefault();
            pick(items[Math.max(0, sel)]);
          }
        }}
        placeholder="Add artists, albums, songs, genres, tags…"
        aria-label="Add seed"
        aria-expanded={shown}
        aria-autocomplete="list"
      />
      {shown && (
        <ul role="listbox" className="absolute top-11 right-0 left-0 z-20 max-h-80 overflow-y-auto rounded-xl border border-line bg-surface-2 py-1 shadow-2xl">
          {items.map((s, i) => (
            <li key={`${s.kind}:${s.id}`} role="option" aria-selected={i === sel}>
              <button
                type="button"
                className={cn("flex w-full items-center gap-3 px-3 py-1.5 text-left", i === sel ? "bg-white/10" : "hover:bg-white/8")}
                onMouseMove={(e) => (e.movementX || e.movementY) && sel !== i && setSel(i)}
                onClick={() => pick(s)}
              >
                {s.kind === "artist" ? (
                  <ArtistImage hash={s.image} name={s.label} size={64} className="size-8" />
                ) : (
                  <Cover hash={s.image} alt="" seed={s.label} size={64} className="size-8" rounded="rounded" />
                )}
                <span className="min-w-0 flex-1">
                  <span dir="auto" className="block truncate text-sm">
                    {s.label}
                  </span>
                  <span className="block truncate text-xs text-muted">
                    {s.kind}
                    {s.sublabel ? ` · ${s.sublabel}` : ""}
                  </span>
                </span>
                <Plus className="size-4 text-muted" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function RadioResult({ res, onSave }: { res: RadioResponse; onSave?: () => void }) {
  const seeds = useRadio((s) => s.seeds);
  const [showExplain, setShowExplain] = useState(false);
  const max = useMemo(() => Math.max(0.0001, ...res.tracks.map((t) => t.score)), [res]);
  const playable = res.tracks.filter((t) => t.track || t.remote?.streamable);
  return (
    <div>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <h2 dir="auto" className="mr-auto text-2xl font-extrabold">
          {res.title}
        </h2>
        <Button variant="primary" icon={<Play className="size-4 fill-current" />} disabled={!playable.length} onClick={() => playRadioResponse(res.tracks, seeds)}>
          Play
        </Button>
        <Button icon={<ListPlus className="size-4" />} onClick={() => playRadioResponse(res.tracks, seeds, 0, "end")}>
          Queue
        </Button>
        {onSave && (
          <Button icon={<Save className="size-4" />} onClick={onSave}>
            Save
          </Button>
        )}
      </div>
      <button type="button" className="mb-3 inline-flex items-center gap-1 text-sm text-muted hover:text-white" onClick={() => setShowExplain(!showExplain)} aria-expanded={showExplain}>
        {showExplain ? <ChevronDown className="size-4" /> : <ChevronRight className="size-4" />} How the engine read your seeds · {res.explain.candidates} candidates · {res.explain.took_ms} ms
      </button>
      {showExplain && (
        <div className="mb-6 rounded-xl border border-line bg-surface p-4">
          <ExplainPanel explain={res.explain} />
        </div>
      )}
      <ol className="space-y-0.5">
        {res.tracks.map((t, i) => (
          <RadioRow key={i} t={t} i={i} max={max} onPlay={() => playRadioResponse(res.tracks, seeds, playable.indexOf(t))} />
        ))}
      </ol>
    </div>
  );
}

function RadioRow({ t, i, max, onPlay }: { t: RadioTrack; i: number; max: number; onPlay: () => void }) {
  const [open, setOpen] = useState(false);
  const title = t.track?.title ?? t.remote?.title ?? "?";
  const artist = t.track?.artist_credit ?? t.remote?.artist ?? "";
  const top = [...t.reasons].sort((a, b) => b.contribution - a.contribution)[0];
  const menus = useMenus();
  const playable = !!t.track || !!t.remote?.streamable;
  const onMenu = (e: React.MouseEvent) => {
    if (t.track) menus.track(e, [t.track]);
    else if (t.remote) menus.remote(e, [t.remote], undefined, undefined, notInterestedSongItems(t.remote.artist, t.remote.title));
  };
  return (
    <li className="rounded-lg hover:bg-white/4" onContextMenu={onMenu}>
      <div
        className="group flex items-center gap-3 px-2 py-1.5 text-sm select-none"
        onDoubleClick={(e) => playable && !fromInteractive(e) && onPlay()}
        onClick={(e) => playable && isCoarsePointer() && !fromInteractive(e) && onPlay()}
      >
        <span className="w-6 text-right text-xs text-muted tabular-nums">{i + 1}</span>
        <div className="relative shrink-0">
          <Cover hash={t.track?.cover} url={t.remote?.artwork_url} alt="" seed={title} size={64} className="size-10" rounded="rounded" />
          <button
            type="button"
            aria-label={`Play ${title}`}
            disabled={!playable}
            onClick={onPlay}
            className="absolute inset-0 flex items-center justify-center rounded bg-black/50 opacity-0 transition group-hover:opacity-100 focus-visible:opacity-100 disabled:hidden"
          >
            <Play className="size-4 fill-white" />
          </button>
        </div>
        <div className="min-w-0 flex-[2]">
          <div className="flex items-center gap-1.5">
            {t.track ? (
              <Link to={`/tracks/${t.track.id}`} dir="auto" className="truncate font-medium hover:underline">
                {title}
              </Link>
            ) : (
              <span dir="auto" className="truncate font-medium">
                {title}
              </span>
            )}
            {t.remote && <ProviderBadge provider={t.remote.provider} />}
          </div>
          <div className="truncate text-xs text-muted">
            <ArtistLinks artists={t.track?.artists} fallback={artist} />
          </div>
        </div>
        <div className="hidden min-w-0 flex-[2] md:block">
          <ScoreBar reasons={t.reasons} max={max} />
          <div dir="auto" className="mt-1 truncate text-[11px] text-muted">
            {top?.label}
          </div>
        </div>
        <span className="w-10 text-right font-mono text-xs text-white/80">{t.score.toFixed(2)}</span>
        <span className="hidden w-12 text-right text-xs text-muted tabular-nums sm:block">{formatDuration(t.track?.duration_ms ?? t.remote?.duration_ms)}</span>
        <IconButton size="sm" label={open ? "Hide reasons" : "Why this track?"} onClick={() => setOpen(!open)} aria-expanded={open}>
          {open ? <X className="size-3.5" /> : <ChevronDown className="size-3.5" />}
        </IconButton>
        <IconButton size="sm" label="More actions" onClick={onMenu} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100">
          <MoreHorizontal className="size-3.5" />
        </IconButton>
      </div>
      {open && (
        <div className="px-12 pb-3">
          <ReasonList reasons={t.reasons} />
        </div>
      )}
    </li>
  );
}
