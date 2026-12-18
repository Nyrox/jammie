import { ProviderBadge } from "@/components/library/Badges";
import { Fragment, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, Search, X } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";

import { onlineSuggestions } from "@/lib/onlineSuggest";
import { playRemote } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { IconButton } from "@/components/ui/Button";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { remoteAlbumPath, remoteArtistPath } from "@/components/remote/RemoteItems";

/** One row of the suggestions: from the library or (marked `online`) from a provider. */
interface Entry {
  key: string;
  label: string;
  /** Second line, e.g. "Album · Artist". */
  detail: string;
  /** Where an online result is from (a badge before the second line). */
  provider?: string;
  artist: boolean;
  hash?: string | null;
  url?: string | null;
  online: boolean;
  open: () => void;
}

const KIND_LABEL: Record<string, string> = { artist: "Artist", album: "Album", track: "Song", playlist: "Playlist", genre: "Genre", tag: "Tag" };

export function TopBar() {
  const navigate = useNavigate();
  const location = useLocation();
  const [q, setQ] = useState("");
  const [focus, setFocus] = useState(false);
  const [debounced, setDebounced] = useState("");
  // Online providers are slower and rate limited: ask them after a longer pause in typing.
  const [remoteQ, setRemoteQ] = useState("");
  const [sel, setSel] = useState(-1);
  const input = useRef<HTMLInputElement>(null);
  const offline = useOffline();

  useEffect(() => {
    const t = setTimeout(() => setDebounced(q.trim()), 180);
    const r = setTimeout(() => setRemoteQ(q.trim()), 450);
    return () => {
      clearTimeout(t);
      clearTimeout(r);
    };
  }, [q]);
  useEffect(() => {
    if (location.pathname === "/search") {
      const p = new URLSearchParams(location.search).get("q");
      if (p !== null) setQ(p);
    }
  }, [location]);
  useEffect(() => {
    const onFocusSearch = () => {
      input.current?.focus();
      input.current?.select();
    };
    window.addEventListener("jammie:focus-search", onFocusSearch);
    return () => window.removeEventListener("jammie:focus-search", onFocusSearch);
  }, []);

  const { data: suggestions } = useQuery({
    queryKey: qk.suggest(debounced),
    queryFn: ({ signal }) => api.search.suggest(debounced, 8, signal),
    enabled: focus && debounced.length >= 2 && !offline,
    staleTime: 60_000,
  });
  // Online search is on unless the Search page is set to the library only.
  const onlineScope = !(location.pathname === "/search" && new URLSearchParams(location.search).get("tab") === "library");
  const { data: remote } = useQuery({
    queryKey: qk.remoteSearch(remoteQ, "", "suggest"),
    queryFn: ({ signal }) => api.remote.search({ q: remoteQ, limit: 5 }, signal),
    enabled: focus && onlineScope && remoteQ.length >= 3 && !offline,
    staleTime: 5 * 60_000,
    retry: false,
  });

  const go = (query: string) => {
    setFocus(false);
    input.current?.blur();
    const tab = location.pathname === "/search" ? new URLSearchParams(location.search).get("tab") : null;
    navigate(`/search?q=${encodeURIComponent(query)}${tab ? `&tab=${tab}` : ""}`);
  };
  const close = () => {
    setFocus(false);
    input.current?.blur();
  };
  const open = (s: NonNullable<typeof suggestions>[number]) => {
    close();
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

  const entries: Entry[] = [
    ...(suggestions ?? []).map<Entry>((s) => ({
      key: `${s.kind}-${s.id}`,
      label: s.label,
      detail: `${KIND_LABEL[s.kind] ?? s.kind}${s.sublabel ? ` · ${s.sublabel}` : ""}`,
      artist: s.kind === "artist",
      hash: s.image,
      online: false,
      open: () => open(s),
    })),
    ...(onlineScope && remoteQ === debounced ? onlineSuggestions(remote, 6, remoteQ) : []).map<Entry>((o) => ({
      key: `online-${o.key}`,
      label: o.label,
      detail: `${KIND_LABEL[o.kind] ?? o.kind}${o.sublabel ? ` · ${o.sublabel}` : ""}`,
      provider: o.item.provider,
      artist: o.kind === "artist",
      url: o.image,
      online: true,
      open: () => {
        close();
        if (o.kind === "artist") navigate(remoteArtistPath(o.item));
        else if (o.kind === "album") navigate(remoteAlbumPath(o.item));
        else if (o.item.streamable) playRemote([o.item], "now");
        else if (o.item.album_id) navigate(remoteAlbumPath({ provider: o.item.provider, id: o.item.album_id }));
        else go(`${o.item.artist} ${o.item.title}`);
      },
    })),
  ];
  const showSuggest = focus && entries.length > 0 && debounced.length >= 2;

  // Phones and tablets navigate with the bottom tabs: the bar (its search box) only on Search.
  const onSearch = location.pathname === "/search";
  return (
    <div className={cn("sticky top-0 z-20 h-14 items-center gap-2 border-b border-transparent bg-bg/80 px-3 backdrop-blur md:px-6", onSearch ? "flex" : "hidden lg:flex")}>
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
          if (sel >= 0 && entries[sel]) entries[sel].open();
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
              setSel((s) => Math.min(entries.length - 1, s + 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setSel((s) => Math.max(-1, s - 1));
            }
          }}
          placeholder="Search artists, albums, songs, genre:…  (Ctrl+K)"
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
            {entries.map((e, i) => (
              <Fragment key={e.key}>
                {e.online && !entries[i - 1]?.online && (
                  <li role="presentation" className={cn("px-3 pt-1.5 pb-0.5 text-[11px] font-semibold tracking-wide text-faint uppercase", i > 0 && "mt-1 border-t border-line pt-2")}>
                    Online
                  </li>
                )}
                <li role="option" aria-selected={i === sel}>
                  <button
                    type="button"
                    onMouseDown={(ev) => ev.preventDefault()}
                    // Real pointer movement only: a list appearing under a resting cursor must not
                    // pre-select an item and hijack Enter.
                    onMouseMove={(ev) => (ev.movementX || ev.movementY) && sel !== i && setSel(i)}
                    onClick={e.open}
                    className={cn("flex w-full items-center gap-3 px-3 py-1.5 text-left", i === sel ? "bg-white/10" : "hover:bg-white/5")}
                  >
                    {e.artist ? (
                      <ArtistImage hash={e.hash} url={e.url} name={e.label} size={64} className="size-8" />
                    ) : (
                      <Cover hash={e.hash} url={e.url} alt={e.label} size={64} className="size-8" rounded="rounded" />
                    )}
                    <span className="min-w-0 flex-1">
                      <span dir="auto" className="block truncate text-sm">
                        {e.label}
                      </span>
                      <span dir="auto" className="flex items-center gap-1.5 truncate text-xs text-muted">
                        {e.provider && <ProviderBadge provider={e.provider} />}
                        <span className="truncate">{e.detail}</span>
                      </span>
                    </span>
                  </button>
                </li>
              </Fragment>
            ))}
          </ul>
        )}
      </form>
    </div>
  );
}
