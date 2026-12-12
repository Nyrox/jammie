import { useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, CloudCheck, LogOut, Menu, RefreshCw, Search, Settings, User, X } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { relativeTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { syncNow } from "@/offline/sync";
import { useAuth } from "@/stores/auth";
import { useNet, useOffline } from "@/stores/net";
import { useUi } from "@/stores/ui";
import { IconButton } from "@/components/ui/Button";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { openMenuAt } from "@/components/ui/ContextMenu";

export function TopBar() {
  const navigate = useNavigate();
  const location = useLocation();
  const [q, setQ] = useState("");
  const [focus, setFocus] = useState(false);
  const [debounced, setDebounced] = useState("");
  const [sel, setSel] = useState(-1);
  const input = useRef<HTMLInputElement>(null);
  const offline = useOffline();
  const syncing = useNet((s) => s.syncing);
  const lastSync = useNet((s) => s.lastSyncAt);
  const outbox = useNet((s) => s.outboxCount);
  const me = useAuth((s) => s.me);

  useEffect(() => {
    const t = setTimeout(() => setDebounced(q.trim()), 180);
    return () => clearTimeout(t);
  }, [q]);
  useEffect(() => {
    if (location.pathname === "/search") {
      const p = new URLSearchParams(location.search).get("q");
      if (p !== null) setQ(p);
    }
  }, [location]);
  useEffect(() => {
    const onFocusSearch = () => input.current?.focus();
    window.addEventListener("jammie:focus-search", onFocusSearch);
    return () => window.removeEventListener("jammie:focus-search", onFocusSearch);
  }, []);

  const { data: suggestions } = useQuery({
    queryKey: qk.suggest(debounced),
    queryFn: ({ signal }) => api.search.suggest(debounced, 8, signal),
    enabled: focus && debounced.length >= 2 && !offline,
    staleTime: 60_000,
  });

  const go = (query: string) => {
    setFocus(false);
    input.current?.blur();
    const tab = location.pathname === "/search" ? new URLSearchParams(location.search).get("tab") : null;
    navigate(`/search?q=${encodeURIComponent(query)}${tab ? `&tab=${tab}` : ""}`);
  };
  const open = (s: NonNullable<typeof suggestions>[number]) => {
    setFocus(false);
    input.current?.blur();
    const path =
      s.kind === "artist"
        ? `/artists/${s.id}`
        : s.kind === "album"
          ? `/albums/${s.id}`
          : s.kind === "track"
            ? `/tracks/${s.id}`
            : s.kind === "playlist"
              ? `/playlists/${s.id}`
              : s.kind === "genre"
                ? `/genres/${s.id}`
                : `/tags/${s.id}`;
    navigate(path);
  };

  const showSuggest = focus && !!suggestions?.length && debounced.length >= 2;

  return (
    <div className="sticky top-0 z-20 flex h-14 items-center gap-2 border-b border-transparent bg-bg/80 px-3 backdrop-blur md:px-6">
      <IconButton label="Open menu" className="lg:hidden" onClick={() => useUi.getState().setMobileNav(true)}>
        <Menu className="size-5" />
      </IconButton>
      <div className="hidden items-center gap-1 md:flex">
        <IconButton label="Back" onClick={() => navigate(-1)}>
          <ChevronLeft className="size-5" />
        </IconButton>
        <IconButton label="Forward" onClick={() => navigate(1)}>
          <ChevronRight className="size-5" />
        </IconButton>
      </div>
      <form
        role="search"
        className="relative max-w-xl flex-1"
        onSubmit={(e) => {
          e.preventDefault();
          if (sel >= 0 && suggestions?.[sel]) open(suggestions[sel]);
          else go(q);
        }}
      >
        <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
        <input
          ref={input}
          dir="auto"
          value={q}
          onChange={(e) => {
            setQ(e.target.value);
            setSel(-1);
          }}
          onFocus={() => setFocus(true)}
          onClick={() => setFocus(true)}
          onBlur={() => setTimeout(() => setFocus(false), 150)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              // First Escape closes the suggestions, the next one leaves the field.
              if (showSuggest) setFocus(false);
              else input.current?.blur();
              setSel(-1);
              return;
            }
            if (!showSuggest) return;
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setSel((s) => Math.min((suggestions?.length ?? 1) - 1, s + 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setSel((s) => Math.max(-1, s - 1));
            }
          }}
          placeholder="Search artists, albums, songs, genre:…  ( / )"
          aria-label="Search"
          aria-autocomplete="list"
          aria-expanded={showSuggest}
          className="h-10 w-full rounded-full border border-line bg-surface-2 pr-10 pl-9 text-sm outline-none placeholder:text-faint hover:border-white/20 focus:border-accent/60"
        />
        {q && (
          <button
            type="button"
            aria-label="Clear search"
            title="Clear search"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              setQ("");
              setSel(-1);
              input.current?.focus();
            }}
            className="absolute top-1/2 right-2 flex size-7 -translate-y-1/2 items-center justify-center rounded-full text-faint hover:bg-white/10 hover:text-white"
          >
            <X className="size-4" />
          </button>
        )}
        {showSuggest && (
          <ul role="listbox" className="absolute top-12 right-0 left-0 z-30 overflow-hidden rounded-xl border border-line bg-surface-2 py-1 shadow-2xl">
            {suggestions!.map((s, i) => (
              <li key={`${s.kind}-${s.id}`} role="option" aria-selected={i === sel}>
                <button
                  type="button"
                  onMouseDown={(e) => e.preventDefault()}
                  // Real pointer movement only: a list appearing under a resting cursor must not
                  // pre-select an item and hijack Enter.
                  onMouseMove={(e) => (e.movementX || e.movementY) && sel !== i && setSel(i)}
                  onClick={() => open(s)}
                  className={cn("flex w-full items-center gap-3 px-3 py-1.5 text-left", i === sel ? "bg-white/10" : "hover:bg-white/5")}
                >
                  {s.kind === "artist" ? (
                    <ArtistImage hash={s.image} name={s.label} size={64} className="size-8" />
                  ) : (
                    <Cover hash={s.image} alt={s.label} size={64} className="size-8" rounded="rounded" />
                  )}
                  <span className="min-w-0 flex-1">
                    <span dir="auto" className="block truncate text-sm">
                      {s.label}
                    </span>
                    <span dir="auto" className="block truncate text-xs text-muted">
                      {s.kind}
                      {s.sublabel ? ` · ${s.sublabel}` : ""}
                    </span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </form>
      <div className="ml-auto flex items-center gap-1">
        <IconButton
          label={
            offline
              ? "Offline"
              : syncing
                ? "Syncing…"
                : `Synced ${relativeTime(lastSync)}${outbox ? ` · ${outbox} pending` : ""}`
          }
          onClick={() => void syncNow()}
        >
          {syncing ? <RefreshCw className="size-4 animate-spin" /> : <CloudCheck className={cn("size-4", outbox && "text-amber-300")} />}
        </IconButton>
        <IconButton
          label="Account"
          onClick={(e) =>
            openMenuAt(
              e,
              [
                { label: me?.username ?? "Account", icon: <User className="size-4" />, disabled: true },
                { label: "Settings", icon: <Settings className="size-4" />, onSelect: () => navigate("/settings") },
                { separator: true },
                { label: "Log out", icon: <LogOut className="size-4" />, onSelect: () => void useAuth.getState().logout() },
              ],
              me?.device.name,
            )
          }
        >
          <User className="size-4" />
        </IconButton>
      </div>
    </div>
  );
}
