import { ArrowDown, ArrowUp, Plus, X } from "lucide-react";
import type { CreditInput } from "@/api/types";
import { IconButton } from "@/components/ui/Button";
import { TextInput } from "@/components/ui/Inputs";
import { creditText } from "./credits";

/** Edit an artist credit as ordered parts: name + join phrase ("A" + " feat. " + "B"). */
export function CreditsEditor({ value, onChange }: { value: CreditInput[]; onChange: (v: CreditInput[]) => void }) {
  const set = (i: number, patch: Partial<CreditInput>) =>
    onChange(
      value.map((p, k) => {
        if (k !== i) return p;
        const next = { ...p, ...patch };
        // Renaming detaches the part from the linked artist (server looks the name up / creates it).
        if (patch.name !== undefined && patch.name !== p.name) delete next.artist_id;
        return next;
      }),
    );
  const swap = (i: number, j: number) => {
    const v = [...value];
    [v[i], v[j]] = [v[j], v[i]];
    onChange(v);
  };
  return (
    <div className="space-y-2">
      {value.map((p, i) => (
        <div key={i} className="flex items-center gap-2">
          <TextInput
            aria-label={`Artist ${i + 1}`}
            value={p.name}
            onChange={(e) => set(i, { name: e.target.value })}
            placeholder="Artist"
            className="flex-[2]"
          />
          <TextInput
            aria-label={`Join phrase after artist ${i + 1}`}
            value={p.join_phrase}
            onChange={(e) => set(i, { join_phrase: e.target.value })}
            placeholder={i + 1 < value.length ? '" & "' : "(end)"}
            className="flex-1 font-mono"
          />
          {p.artist_id && (
            <span className="text-[10px] text-faint uppercase" title="Linked to an existing library artist">
              linked
            </span>
          )}
          <IconButton size="sm" label="Move up" disabled={i === 0} onClick={() => swap(i, i - 1)}>
            <ArrowUp className="size-3.5" />
          </IconButton>
          <IconButton size="sm" label="Move down" disabled={i === value.length - 1} onClick={() => swap(i, i + 1)}>
            <ArrowDown className="size-3.5" />
          </IconButton>
          <IconButton size="sm" label="Remove artist" onClick={() => onChange(value.filter((_, k) => k !== i))}>
            <X className="size-3.5" />
          </IconButton>
        </div>
      ))}
      <div className="flex items-center gap-3">
        <button
          type="button"
          className="inline-flex items-center gap-1 text-xs text-accent hover:underline"
          onClick={() => {
            const v = value.map((p, k) => (k === value.length - 1 && !p.join_phrase ? { ...p, join_phrase: " & " } : p));
            onChange([...v, { name: "", join_phrase: "" }]);
          }}
        >
          <Plus className="size-3.5" /> Add artist
        </button>
        <span dir="auto" className="truncate text-xs text-muted">
          Preview: {creditText(value) || "—"}
        </span>
      </div>
    </div>
  );
}
