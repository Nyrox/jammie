import { useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowDownAZ, ArrowUpAZ, ArrowUpDown, HelpCircle, Play, Search, Shuffle, X } from "lucide-react";
import { openMenuAt } from "@/components/ui/ContextMenu";
import type { LetterIndex, SortOrder } from "@/api/types";
import { FILTER_FIELDS } from "@/lib/query";
import { naturalOrder } from "@/lib/sortOrder";
import { cn, debounce } from "@/lib/utils";
import { Select, TextInput } from "@/components/ui/Inputs";
import { IconButton } from "@/components/ui/Button";
import { useDismiss } from "@/components/ui/hooks";

export function SortControls<T extends string>({
  options,
  sort,
  order,
  onChange,
}: {
  options: { value: T; label: string }[];
  sort: T;
  order: SortOrder;
  onChange: (sort: T, order: SortOrder) => void;
}) {
  const current = options.find((o) => o.value === sort)?.label ?? "Sort";
  return (
    <>
      {/* Phones: one button, the choices in the bottom sheet. */}
      <IconButton
        label={`Sort: ${current}`}
        className="sm:hidden"
        onClick={(e) =>
          openMenuAt(
            e,
            [
              ...options.map((o) => ({
                label: o.label,
                checked: o.value === sort,
                onSelect: () => onChange(o.value, o.value === sort ? order : naturalOrder(o.value)),
              })),
              { separator: true },
              {
                label: order === "asc" ? "Ascending" : "Descending",
                icon: order === "asc" ? <ArrowDownAZ className="size-4" /> : <ArrowUpAZ className="size-4" />,
                onSelect: () => onChange(sort, order === "asc" ? "desc" : "asc"),
              },
            ],
            "Sort by",
          )
        }
      >
        <ArrowUpDown className="size-5" />
      </IconButton>
    <div className="hidden items-center sm:flex">
      {/* A newly picked sort starts in its natural direction (dates and counts newest/biggest first). */}
      <Select
        aria-label="Sort by"
        title="Sort by"
        value={sort}
        onChange={(e) => onChange(e.target.value as T, naturalOrder(e.target.value))}
        className="field-sizing-content w-auto rounded-full! border-transparent! bg-transparent! pl-3 text-white/80 hover:bg-white/8! hover:text-white focus:ring-0! [&>option]:bg-surface-2"
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </Select>
      <IconButton
        label={order === "asc" ? "Ascending" : "Descending"}
        onClick={() => onChange(sort, order === "asc" ? "desc" : "asc")}
      >
        {order === "asc" ? <ArrowDownAZ className="size-4" /> : <ArrowUpAZ className="size-4" />}
      </IconButton>
    </div>
    </>
  );
}

/** Filter box accepting the query language (`genre:shoegaze year:1990..1995`). */
export function FilterBox({
  value,
  onChange,
  placeholder,
  collapsible = false,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  /** A search icon until clicked (and again once emptied and left), for toolbars. */
  collapsible?: boolean;
}) {
  const [text, setText] = useState(value);
  const [help, setHelp] = useState(false);
  const [open, setOpen] = useState(!!value);
  useEffect(() => setText(value), [value]);
  const [push] = useState(() => debounce((v: string) => onChange(v), 350));
  const box = useRef<HTMLDivElement>(null);
  useDismiss(box, help, () => setHelp(false));
  if (collapsible && !open && !text)
    return (
      <IconButton label="Filter" onClick={() => setOpen(true)}>
        <Search className="size-[18px]" />
      </IconButton>
    );
  return (
    <div
      className={cn("relative", collapsible ? "w-44 animate-[grow-in_150ms_ease-out] sm:w-64" : "w-full max-w-md")}
      ref={box}
      onBlur={(e) => {
        if (collapsible && !text && !help && !e.currentTarget.contains(e.relatedTarget as Node | null)) setOpen(false);
      }}
    >
      <TextInput
        autoFocus={collapsible}
        icon={<Search className="size-4" />}
        placeholder={placeholder ?? "Filter… e.g. genre:jazz year:1960..1969"}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          push(e.target.value);
        }}
        onKeyDown={(e) => {
          // Apply immediately instead of waiting for the debounce.
          if (e.key === "Enter") {
            e.preventDefault();
            push.cancel();
            onChange(text);
          } else if (e.key === "Escape" && text) {
            e.stopPropagation();
            push.cancel();
            setText("");
            onChange("");
          } else if (e.key === "Escape" && collapsible) {
            e.stopPropagation();
            setOpen(false);
          }
        }}
        aria-label="Filter"
        className={cn("[&_input]:pr-16", collapsible && "[&_input]:rounded-full! [&_input]:border-transparent! [&_input]:bg-white/8! [&_input]:focus:bg-white/12!")}
      />
      <div className="absolute top-1/2 right-1 flex -translate-y-1/2 items-center">
        {text && (
          <IconButton
            size="sm"
            label="Clear filter"
            onClick={() => {
              push.cancel();
              setText("");
              onChange("");
            }}
          >
            <X className="size-3.5" />
          </IconButton>
        )}
        <IconButton size="sm" label="Filter syntax" active={help} aria-expanded={help} onClick={() => setHelp(!help)}>
          <HelpCircle className="size-3.5" />
        </IconButton>
      </div>
      {help && (
        <div className="absolute top-11 right-0 z-30 w-80 rounded-xl border border-line bg-surface-2 p-3 text-xs shadow-2xl">
          <p className="mb-2 text-muted">Combine free text with filters. Prefix with - to negate.</p>
          <ul className="space-y-1">
            {FILTER_FIELDS.map((f) => (
              <li key={f.field} className="flex gap-2">
                <button
                  type="button"
                  className="font-mono text-accent hover:underline"
                  onClick={() => {
                    const v = `${text} ${f.example}`.trim();
                    setText(v);
                    onChange(v);
                  }}
                >
                  {f.example}
                </button>
                <span className="text-muted">{f.help}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

const LETTERS = ["#", ..."ABCDEFGHIJKLMNOPQRSTUVWXYZ"];

/** A–Z bar; letters without entries are dimmed. Clicking filters to that initial. */
export function LetterBar({
  index,
  value,
  onChange,
}: {
  index?: LetterIndex;
  value: string | null;
  onChange: (l: string | null) => void;
}) {
  const available = new Set(index?.letters.map((l) => l.letter.toUpperCase()));
  return (
    <nav aria-label="Jump to letter" className="hide-scrollbar hidden gap-0.5 overflow-x-auto sm:flex">
      <button
        type="button"
        onClick={() => onChange(null)}
        className={cn("h-7 shrink-0 rounded px-2 text-xs", value === null ? "bg-white text-black" : "text-muted hover:bg-white/10")}
      >
        All
      </button>
      {LETTERS.map((l) => {
        const has = !index || available.has(l);
        return (
          <button
            key={l}
            type="button"
            disabled={!has}
            onClick={() => onChange(value === l ? null : l)}
            className={cn(
              "h-7 w-6 shrink-0 rounded text-xs font-medium",
              value === l ? "bg-accent text-accent-fg" : has ? "text-white/80 hover:bg-white/10" : "text-white/20",
            )}
          >
            {l}
          </button>
        );
      })}
    </nav>
  );
}

/** The big round Play of a list's toolbar. */
export function PlayCircle({ onClick, disabled, label = "Play" }: { onClick: () => void; disabled?: boolean; label?: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onClick}
      className="flex size-12 shrink-0 items-center justify-center rounded-full bg-accent text-accent-fg shadow-lg shadow-black/30 transition enabled:hover:scale-105 enabled:hover:brightness-110 enabled:active:scale-95 disabled:opacity-40"
    >
      <Play className="ml-0.5 size-5 fill-current" />
    </button>
  );
}

export function ShuffleButton({ onClick, disabled }: { onClick: () => void; disabled?: boolean }) {
  return (
    <IconButton label="Shuffle" size="lg" disabled={disabled} onClick={onClick}>
      <Shuffle className="size-5" />
    </IconButton>
  );
}

/**
 * A list's controls in one row: what plays on the left (`children`), finding and arranging
 * (filter, sort, view) on the right.
 */
export function ListToolbar({ children, tools }: { children?: ReactNode; tools?: ReactNode }) {
  return (
    <div className="flex min-h-12 items-center gap-2">
      {children}
      <div className="ml-auto flex items-center gap-1">{tools}</div>
    </div>
  );
}
