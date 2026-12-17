import { useState } from "react";
import { ExternalLink as ExternalLinkIcon, Link2, Plus, Tags } from "lucide-react";
import { toastFor } from "@/lib/notify";
import type { ExternalLink, GenreWeight, TagRef } from "@/api/types";
import { api, type EntityPath } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities } from "@/api/queryClient";
import { providerLabel } from "@/lib/format";
import { useUi, type TagTarget } from "@/stores/ui";
import { Chip } from "@/components/ui/Misc";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { Field, Select, TextInput } from "@/components/ui/Inputs";
const toast = toastFor("library");

export function GenreChips({ genres, max = 8 }: { genres: GenreWeight[]; max?: number }) {
  if (!genres.length) return null;
  return (
    <div className="flex flex-wrap gap-1.5">
      {genres.slice(0, max).map((g) => (
        <Chip key={g.id} to={`/genres/${g.id}`} className="hover:border-accent/50">
          <span title={`${Math.round(g.weight * 100)}% · from ${g.sources.map(providerLabel).join(", ") || "library"}`}>{g.name}</span>
        </Chip>
      ))}
    </div>
  );
}

export function TagChips({ tags, target }: { tags: TagRef[]; target?: Omit<TagTarget, "tags"> }) {
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {tags.map((t) => (
        <Chip key={t.id} to={`/tags/${t.id}`} color={t.color ?? undefined}>
          {t.name}
        </Chip>
      ))}
      {target && (
        <button
          type="button"
          onClick={() => useUi.getState().openTagEditor({ ...target, tags: tags.map((t) => t.name) })}
          // Phones: "Edit tags…" is in the item's menu.
          className="hidden h-7 items-center gap-1 rounded-full border border-dashed border-line px-2.5 text-xs text-muted hover:border-white/40 hover:text-white sm:inline-flex"
        >
          {tags.length ? <Tags className="size-3.5" /> : <Plus className="size-3.5" />}
          {tags.length ? "Edit tags" : "Add tags"}
        </button>
      )}
    </div>
  );
}

const LINK_PROVIDERS = ["bandcamp", "rym", "discogs", "musicbrainz", "spotify", "youtube", "soundcloud", "lastfm", "wikipedia", "homepage"];

export function LinksList({ links, entity, id }: { links: ExternalLink[]; entity?: EntityPath; id?: string }) {
  const [adding, setAdding] = useState(false);
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {links
        .filter((l) => l.url)
        .map((l) => (
          <a
            key={`${l.provider}:${l.external_id}`}
            href={l.url!}
            target="_blank"
            rel="noreferrer noopener"
            title={`${providerLabel(l.provider)}${l.verified ? " (verified)" : ` (confidence ${Math.round(l.confidence * 100)}%)`}`}
            className="inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-white/5 px-3 text-xs text-white/80 hover:bg-white/10"
          >
            {providerLabel(l.provider)}
            <ExternalLinkIcon className="size-3 opacity-60" />
          </a>
        ))}
      {entity && id && (
        <>
          <button
            type="button"
            onClick={() => setAdding(true)}
            className="inline-flex h-7 items-center gap-1 rounded-full border border-dashed border-line px-2.5 text-xs text-muted hover:text-white"
          >
            <Link2 className="size-3.5" /> Add link
          </button>
          <AddLinkDialog open={adding} onClose={() => setAdding(false)} entity={entity} id={id} />
        </>
      )}
    </div>
  );
}

function guessProvider(url: string): string {
  const u = url.toLowerCase();
  if (u.includes("bandcamp.com")) return "bandcamp";
  if (u.includes("rateyourmusic.com")) return "rym";
  if (u.includes("discogs.com")) return "discogs";
  if (u.includes("musicbrainz.org")) return "musicbrainz";
  if (u.includes("spotify.com")) return "spotify";
  if (u.includes("youtube.com") || u.includes("youtu.be")) return "youtube";
  if (u.includes("soundcloud.com")) return "soundcloud";
  if (u.includes("last.fm")) return "lastfm";
  if (u.includes("wikipedia.org")) return "wikipedia";
  return "homepage";
}

function AddLinkDialog({ open, onClose, entity, id }: { open: boolean; onClose: () => void; entity: EntityPath; id: string }) {
  const [url, setUrl] = useState("");
  const [provider, setProvider] = useState("homepage");
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Add external link"
      description="Linking e.g. a Bandcamp, RateYourMusic or Discogs page improves enrichment (genres, covers, sources)."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!url.trim()}
            onClick={async () => {
              setBusy(true);
              try {
                await api.entity.addLink(entity, id, { provider, url: url.trim() });
                invalidateEntities([entity === "albums" ? "album" : entity === "artists" ? "artist" : "track"]);
                toast.success("Link added");
                setUrl("");
                onClose();
              } catch (e) {
                toast.error(errorMessage(e));
              } finally {
                setBusy(false);
              }
            }}
          >
            Add
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="URL">
          <TextInput
            value={url}
            onChange={(e) => {
              setUrl(e.target.value);
              setProvider(guessProvider(e.target.value));
            }}
            placeholder="https://…"
          />
        </Field>
        <Field label="Provider">
          <Select value={provider} onChange={(e) => setProvider(e.target.value)}>
            {LINK_PROVIDERS.map((p) => (
              <option key={p} value={p}>
                {providerLabel(p)}
              </option>
            ))}
          </Select>
        </Field>
      </div>
    </Dialog>
  );
}
