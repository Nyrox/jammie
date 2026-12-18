import { plural } from "@/lib/format";
import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCcw } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import type {
  AlbumDetail,
  AlbumPatch,
  AlbumType,
  ArtistDetail,
  ArtistPatch,
  CreditInput,
  GenreWeight,
  TrackDetail,
  TrackPatch,
  TrackSummary,
} from "@/api/types";
import { useUi, type EditTarget } from "@/stores/ui";
import { cn } from "@/lib/utils";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { Checkbox, Select, TextArea, TextInput } from "@/components/ui/Inputs";
import { Chip, ErrorState, Loading } from "@/components/ui/Misc";
import { InfoTip } from "@/components/ui/InfoTip";
import { CreditsEditor } from "./CreditsEditor";
import { creditsFrom, sameCredits } from "./credits";
const toast = toastFor("library");

const ALBUM_TYPES: AlbumType[] = [
  "album",
  "ep",
  "single",
  "compilation",
  "live",
  "soundtrack",
  "remix",
  "mixtape",
  "broadcast",
  "other",
];

type FieldKind = "text" | "textarea" | "number" | "select" | "credits" | "list";
interface FieldSpec {
  key: string;
  label: string;
  kind: FieldKind;
  options?: string[];
  hint?: string;
  wide?: boolean;
}
type Values = Record<string, string | CreditInput[]>;

const ALBUM_FIELDS: FieldSpec[] = [
  { key: "title", label: "Title", kind: "text", wide: true },
  { key: "artists", label: "Album artists", kind: "credits", wide: true },
  { key: "album_type", label: "Type", kind: "select", options: ALBUM_TYPES },
  { key: "secondary_types", label: "Secondary types", kind: "list", hint: "Comma separated (e.g. live, remix)" },
  { key: "release_date", label: "Release date", kind: "text", hint: "YYYY, YYYY-MM or YYYY-MM-DD" },
  { key: "label", label: "Label", kind: "text" },
  { key: "catalog_number", label: "Catalog number", kind: "text" },
  { key: "country", label: "Country", kind: "text", hint: "ISO code, e.g. JP" },
  { key: "mb_release_group_id", label: "MusicBrainz release group", kind: "text", wide: true },
  { key: "comment", label: "Comment", kind: "textarea", wide: true },
];
const TRACK_FIELDS: FieldSpec[] = [
  { key: "title", label: "Title", kind: "text", wide: true },
  { key: "artists", label: "Song artists", kind: "credits", wide: true },
  { key: "disc_number", label: "Disc", kind: "number" },
  { key: "track_number", label: "Track number", kind: "number" },
  { key: "disc_title", label: "Disc title", kind: "text" },
  { key: "bpm", label: "BPM", kind: "number" },
  { key: "musical_key", label: "Key", kind: "text" },
  { key: "isrc", label: "ISRC", kind: "text" },
  { key: "mb_recording_id", label: "MusicBrainz recording", kind: "text", wide: true },
  { key: "lyrics", label: "Lyrics", kind: "textarea", wide: true },
];
const BULK_FIELDS: FieldSpec[] = [
  { key: "artists", label: "Song artists", kind: "credits", wide: true },
  { key: "disc_number", label: "Disc", kind: "number" },
  { key: "disc_title", label: "Disc title", kind: "text" },
  { key: "bpm", label: "BPM", kind: "number" },
  { key: "musical_key", label: "Key", kind: "text" },
];
const ARTIST_FIELDS: FieldSpec[] = [
  { key: "name", label: "Name", kind: "text", wide: true },
  { key: "sort_name", label: "Sort name", kind: "text", hint: "e.g. “Beatles, The” or a romanisation for CJK names" },
  { key: "disambiguation", label: "Disambiguation", kind: "text" },
  { key: "kind", label: "Kind", kind: "select", options: ["", "person", "group", "orchestra", "choir", "character", "other"] },
  { key: "country", label: "Country", kind: "text" },
  { key: "begin_date", label: "Begin", kind: "text" },
  { key: "end_date", label: "End", kind: "text" },
  { key: "mbid", label: "MusicBrainz id", kind: "text", wide: true },
  { key: "bio", label: "Biography", kind: "textarea", wide: true },
];

const s = (v: unknown): string => (v === null || v === undefined ? "" : String(v));

function albumValues(d: AlbumDetail): Values {
  const a = d.album;
  return {
    title: a.title,
    artists: creditsFrom(a.artist_credit, a.artists),
    album_type: a.album_type,
    secondary_types: d.secondary_types.join(", "),
    release_date: s(a.release_date ?? a.year),
    label: s(d.label),
    catalog_number: s(d.catalog_number),
    country: s(d.country),
    mb_release_group_id: s(d.mb_release_group_id),
    comment: s(d.comment),
  };
}
function trackValues(d: TrackDetail): Values {
  const t = d.track;
  return {
    title: t.title,
    artists: creditsFrom(t.artist_credit, t.artists),
    disc_number: s(t.disc_number),
    track_number: s(t.track_number),
    disc_title: s(d.disc_title),
    bpm: s(d.bpm),
    musical_key: s(d.musical_key),
    isrc: s(d.isrc),
    mb_recording_id: s(d.mb_recording_id),
    lyrics: s(d.lyrics),
  };
}
function artistValues(d: ArtistDetail): Values {
  const a = d.artist;
  return {
    name: a.name,
    sort_name: a.sort_name,
    disambiguation: s(a.disambiguation),
    kind: s(d.kind),
    country: s(d.country),
    begin_date: s(d.begin_date),
    end_date: s(d.end_date),
    mbid: s(d.mbid),
    bio: s(d.bio),
  };
}
function bulkValues(tracks: TrackSummary[]): Values {
  const first = tracks[0];
  const same = <T,>(f: (t: TrackSummary) => T) => tracks.every((t) => f(t) === f(first));
  return {
    artists: same((t) => t.artist_credit) ? creditsFrom(first.artist_credit, first.artists) : [],
    disc_number: same((t) => t.disc_number) ? s(first.disc_number) : "",
    disc_title: "",
    bpm: "",
    musical_key: "",
  };
}

function changed(a: string | CreditInput[] | undefined, b: string | CreditInput[] | undefined): boolean {
  if (Array.isArray(a) || Array.isArray(b)) return !sameCredits((a as CreditInput[]) ?? [], (b as CreditInput[]) ?? []);
  return (a ?? "") !== (b ?? "");
}

/** Convert form values to a patch body. Numbers parse; lists split; credits filter blanks. */
function toPatch(fields: FieldSpec[], values: Values, keys: string[]): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const k of keys) {
    const spec = fields.find((f) => f.key === k);
    if (!spec) continue;
    const v = values[k];
    if (spec.kind === "credits") out[k] = (v as CreditInput[]).filter((p) => p.name.trim());
    else if (spec.kind === "number") {
      const n = Number((v as string).trim());
      if ((v as string).trim() === "" || !Number.isFinite(n)) throw new Error(`${spec.label} must be a number`);
      out[k] = n;
    } else if (spec.kind === "list")
      out[k] = (v as string)
        .split(",")
        .map((x) => x.trim())
        .filter(Boolean);
    else out[k] = v;
  }
  return out;
}

export function EditDialog() {
  const target = useUi((st) => st.edit);
  const close = () => useUi.getState().openEdit(null);
  return (
    <Dialog
      open={!!target}
      onClose={close}
      size="lg"
      title={
        target?.kind === "album"
          ? "Edit album"
          : target?.kind === "artist"
            ? "Edit artist"
            : target?.kind === "track"
              ? "Edit song"
              : target
                ? `Edit ${target.tracks.length} songs`
                : ""
      }
      description="Edited fields become manual overrides — automatic enrichment never changes them. Revert a field to hand it back."
    >
      {target && <EditBody key={target.kind === "tracks" ? target.tracks.map((t) => t.id).join() : target.id} target={target} onDone={close} />}
    </Dialog>
  );
}

function EditBody({ target, onDone }: { target: EditTarget; onDone: () => void }) {
  const qc = useQueryClient();
  const formId = useId();
  const id = target.kind === "tracks" ? "" : target.id;
  const q = useQuery({
    queryKey:
      target.kind === "album" ? qk.album(id) : target.kind === "track" ? qk.track(id) : target.kind === "artist" ? qk.artist(id) : ["noop"],
    queryFn: async (): Promise<AlbumDetail | TrackDetail | ArtistDetail | null> => {
      if (target.kind === "album") return api.albums.get(id);
      if (target.kind === "track") return api.tracks.get(id);
      if (target.kind === "artist") return api.artists.get(id);
      return null;
    },
    enabled: target.kind !== "tracks",
    staleTime: 0,
  });

  const fields = target.kind === "album" ? ALBUM_FIELDS : target.kind === "track" ? TRACK_FIELDS : target.kind === "artist" ? ARTIST_FIELDS : BULK_FIELDS;
  const initial = useMemo<Values | null>(() => {
    if (target.kind === "tracks") return bulkValues(target.tracks);
    if (!q.data) return null;
    if (target.kind === "album") return albumValues(q.data as AlbumDetail);
    if (target.kind === "track") return trackValues(q.data as TrackDetail);
    return artistValues(q.data as ArtistDetail);
  }, [q.data, target]);

  const [values, setValues] = useState<Values | null>(null);
  const [bulkApply, setBulkApply] = useState<Set<string>>(new Set());
  const [genres, setGenres] = useState<string[] | null>(null);
  const [genreInput, setGenreInput] = useState("");
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    if (initial) setValues(initial);
  }, [initial]);

  const detail = q.data as (AlbumDetail | TrackDetail | ArtistDetail | null | undefined);
  const overrides = new Set(detail?.overrides ?? []);
  const provenance = detail?.provenance ?? {};
  const currentGenres: GenreWeight[] = detail && "genres" in detail ? detail.genres : [];

  if (target.kind !== "tracks" && q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  if (!values || !initial) return <Loading />;

  const dirty =
    target.kind === "tracks" ? [...bulkApply] : fields.map((f) => f.key).filter((k) => changed(values[k], initial[k]));

  const revert = async (field: string) => {
    try {
      if (target.kind === "album") qc.setQueryData(qk.album(id), await api.albums.revert(id, field));
      else if (target.kind === "track") qc.setQueryData(qk.track(id), await api.tracks.revert(id, field));
      else if (target.kind === "artist") qc.setQueryData(qk.artist(id), await api.artists.revert(id, field));
      invalidateEntities([target.kind === "tracks" ? "track" : target.kind]);
      toast.success(`Reverted ${field}`);
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  const save = async () => {
    setSaving(true);
    try {
      const body = toPatch(fields, values, dirty);
      if (target.kind === "album" && dirty.length) qc.setQueryData(qk.album(id), await api.albums.patch(id, body as AlbumPatch));
      else if (target.kind === "track" && dirty.length) qc.setQueryData(qk.track(id), await api.tracks.patch(id, body as TrackPatch));
      else if (target.kind === "artist" && dirty.length) qc.setQueryData(qk.artist(id), await api.artists.patch(id, body as ArtistPatch));
      else if (target.kind === "tracks" && dirty.length)
        await api.tracks.bulkPatch({ track_ids: target.tracks.map((t) => t.id), patch: body as TrackPatch });
      if (genres && target.kind !== "tracks") {
        const path = target.kind === "album" ? "albums" : target.kind === "track" ? "tracks" : "artists";
        await api.entity.setGenres(path, id, { genres });
      }
      invalidateEntities(target.kind === "artist" ? ["artist", "album", "track"] : ["album", "track", "artist", "genre"]);
      toast.success("Saved");
      onDone();
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  const shownGenres = genres ?? currentGenres.map((g) => g.name);
  const genresOverridden = overrides.has("genres");

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        {fields.map((f) => {
          const isOverride = overrides.has(f.key);
          const origin = provenance[f.key];
          const right: ReactNode = (
            <>
              {origin && !isOverride && <span className="normal-case text-faint">from {origin}</span>}
              {isOverride && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.preventDefault();
                    void revert(f.key);
                  }}
                  className="inline-flex items-center gap-1 rounded bg-amber-400/15 px-1.5 py-0.5 text-[10px] text-amber-300 normal-case hover:bg-amber-400/25"
                  title="This field is a manual override. Click to revert to automatic metadata."
                  aria-label={`Revert ${f.label} (manual override)`}
                >
                  <RotateCcw className="size-3" /> override · revert
                </button>
              )}
              {target.kind === "tracks" && (
                <span className="normal-case">
                  <Checkbox
                    checked={bulkApply.has(f.key)}
                    onChange={(v) => {
                      const n = new Set(bulkApply);
                      if (v) n.add(f.key);
                      else n.delete(f.key);
                      setBulkApply(n);
                    }}
                    label="apply"
                  />
                </span>
              )}
            </>
          );
          const set = (v: string | CreditInput[]) => {
            setValues({ ...values, [f.key]: v });
            if (target.kind === "tracks") setBulkApply((b) => new Set(b).add(f.key));
          };
          const v = values[f.key];
          const ctlId = `${formId}-${f.key}`;
          const ctl =
            f.kind === "credits" ? (
              <CreditsEditor value={v as CreditInput[]} onChange={set} />
            ) : f.kind === "textarea" ? (
              <TextArea id={ctlId} rows={f.key === "lyrics" || f.key === "bio" ? 8 : 3} value={v as string} onChange={(e) => set(e.target.value)} />
            ) : f.kind === "select" ? (
              <Select id={ctlId} value={v as string} onChange={(e) => set(e.target.value)}>
                {f.options!.map((o) => (
                  <option key={o} value={o}>
                    {o || "—"}
                  </option>
                ))}
              </Select>
            ) : (
              <TextInput
                id={ctlId}
                inputMode={f.kind === "number" ? "numeric" : undefined}
                value={v as string}
                onChange={(e) => set(e.target.value)}
              />
            );
          return (
            <div key={f.key} className={cn(f.wide && "sm:col-span-2", changed(v, initial[f.key]) && "rounded-lg ring-1 ring-accent/40 ring-offset-4 ring-offset-surface-2")}>
              {f.kind === "credits" ? (
                <div>
                  <div className="mb-1 flex items-center gap-2 text-xs font-medium tracking-wide text-muted uppercase">
                    <span className="flex-1">{f.label}</span>
                    {right}
                  </div>
                  {ctl}
                </div>
              ) : (
                // Not a <Field>: its <label> would wrap the "override · revert" button (or the
                // bulk "apply" checkbox), and a label's first button/input becomes its control —
                // clicking the field name would revert the override and the input would lose
                // its accessible name.
                <div>
                  <div className="mb-1 flex items-center gap-2 text-xs font-medium tracking-wide text-muted uppercase">
                    <label htmlFor={ctlId} className="flex-1">
                      {f.label}
                    </label>
                    {right}
                  </div>
                  {ctl}
                  {f.hint && <span className="mt-1 block text-xs text-faint">{f.hint}</span>}
                </div>
              )}
            </div>
          );
        })}
        {target.kind !== "tracks" && (
          <div className="sm:col-span-2">
            <div className="mb-1 flex items-center gap-2 text-xs font-medium tracking-wide text-muted uppercase">
              <span className="flex-1">Genres</span>
              {genresOverridden && (
                <button
                  type="button"
                  className="inline-flex items-center gap-1 rounded bg-amber-400/15 px-1.5 py-0.5 text-[10px] text-amber-300 normal-case transition hover:bg-amber-400/25 hover:text-amber-200"
                  onClick={() => setGenres([])}
                  title="Clear the manual genre list so automatic genres apply again"
                >
                  <RotateCcw className="size-3" /> override · revert
                </button>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {shownGenres.map((g) => {
                const w = currentGenres.find((x) => x.name === g);
                return (
                  <Chip key={g} onRemove={() => setGenres(shownGenres.filter((x) => x !== g))}>
                    {g}
                    {w && genres === null && (
                      <span className="ml-1 text-faint">
                        {Math.round(w.weight * 100)}% · {w.sources.join(", ")}
                      </span>
                    )}
                  </Chip>
                );
              })}
              <input
                dir="auto"
                value={genreInput}
                onChange={(e) => setGenreInput(e.target.value)}
                onKeyDown={(e) => {
                  if ((e.key === "Enter" || e.key === ",") && genreInput.trim()) {
                    e.preventDefault();
                    const g = genreInput.trim();
                    if (!shownGenres.includes(g)) setGenres([...shownGenres, g]);
                    setGenreInput("");
                  }
                }}
                placeholder="Add genre…"
                aria-label="Add genre"
                className="h-7 min-w-32 flex-1 rounded-full border border-line bg-transparent px-3 text-xs outline-none focus:border-accent/60"
              />
            </div>
            {genres !== null && genres.length === 0 && (
              <p className="mt-1 flex items-center gap-1.5 text-xs text-muted">
                Automatic genres
                <InfoTip text="With no genres listed the override is removed, and automatic genres (MusicBrainz, RYM, Last.fm…) apply." />
              </p>
            )}
          </div>
        )}
      </div>
      {/* Pinned to the bottom like other dialogs' footer bar (the form scrolls above it). */}
      <div className="sticky -bottom-4 -mx-5 mt-6 -mb-4 flex items-center justify-end gap-2 border-t border-line bg-surface px-5 py-3">
        <span className="mr-auto text-xs text-muted">
          {dirty.length || genres ? plural(dirty.length + (genres ? 1 : 0), "change") : "No changes"}
        </span>
        <Button variant="ghost" onClick={onDone}>
          Cancel
        </Button>
        <Button variant="primary" type="submit" loading={saving} disabled={!dirty.length && !genres}>
          Save
        </Button>
      </div>
    </form>
  );
}
