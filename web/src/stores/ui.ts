import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { ReactNode } from "react";
import type { AlbumSummary, ArtistSummary, EntityType, RemoteTrack, SortOrder, TrackSummary } from "@/api/types";

export interface MenuItem {
  key?: string;
  label?: string;
  icon?: ReactNode;
  /** Shown at the end of the item (a shortcut, a source's badge…). */
  hint?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  separator?: boolean;
  checked?: boolean;
  onSelect?: () => void;
}

export interface MenuState {
  x: number;
  y: number;
  items: MenuItem[];
  title?: string;
}

/** Targets for "Add to playlist". */
export interface PlaylistTarget {
  tracks: TrackSummary[];
  remote: RemoteTrack[];
}

export interface TagTarget {
  entity: Extract<EntityType, "artist" | "album" | "track">;
  id: string;
  label: string;
  tags: string[];
}

export type EditTarget =
  | { kind: "album"; id: string }
  | { kind: "track"; id: string }
  | { kind: "artist"; id: string }
  | { kind: "tracks"; tracks: TrackSummary[] };

export interface ConfirmRequest {
  title: string;
  message?: string;
  confirmLabel?: string;
  danger?: boolean;
  resolve: (ok: boolean) => void;
}

interface UiStore {
  queueOpen: boolean;
  nowPlayingOpen: boolean;
  /** The Now Playing panel's tab. */
  nowPlayingTab: "info" | "lyrics" | "queue" | "why";
  /** Show romanized lines under Japanese lyrics. */
  lyricsRomaji: boolean;
  /** Size of text, icons and spacing (1 = default). */
  uiScale: number;
  /** This app lends its connection to the server's YouTube downloads (apps only). */
  shareConnection: boolean;
  /** Which notifications show (Settings → Notifications). */
  notifications: { enabled: boolean; errors: boolean; playback: boolean; downloads: boolean; activity: boolean; library: boolean };
  mobileNavOpen: boolean;
  devicesOpen: boolean;
  menu: MenuState | null;
  addToPlaylist: PlaylistTarget | null;
  tagEditor: TagTarget | null;
  edit: EditTarget | null;
  confirm: ConfirmRequest | null;
  albumView: "grid" | "list";
  /** Albums page: include singles (hidden by default; artist pages always show them). */
  albumSingles: boolean;
  /** Last sort picked on each library list (albums, artists, songs), per device. */
  listSorts: Record<string, { sort: string; order: SortOrder }>;
  /** Discover's "Missing from your artists": tracks or albums. */
  discoverMissing: "tracks" | "albums";
  /** Sections folded away, by key. */
  collapsed: Record<string, boolean>;
  setQueueOpen(v: boolean): void;
  toggleQueue(): void;
  setNowPlaying(v: boolean): void;
  setMobileNav(v: boolean): void;
  setDevicesOpen(v: boolean): void;
  openMenu(m: MenuState): void;
  closeMenu(): void;
  openAddToPlaylist(t: PlaylistTarget | null): void;
  openTagEditor(t: TagTarget | null): void;
  openEdit(t: EditTarget | null): void;
  setNowPlayingTab(t: UiStore["nowPlayingTab"]): void;
  setLyricsRomaji(v: boolean): void;
  setUiScale(v: number): void;
  setShareConnection(v: boolean): void;
  setNotifications(patch: Partial<UiStore["notifications"]>): void;
  setConfirm(c: ConfirmRequest | null): void;
  setAlbumView(v: "grid" | "list"): void;
  setAlbumSingles(v: boolean): void;
  setListSort(list: string, sort: string, order: SortOrder): void;
  setDiscoverMissing(v: "tracks" | "albums"): void;
  toggleCollapsed(key: string): void;
}

export const useUi = create<UiStore>()(
  persist(
    (set, get) => ({
      queueOpen: false,
      nowPlayingOpen: false,
      nowPlayingTab: "info",
      lyricsRomaji: true,
      shareConnection: false,
      uiScale: 1,
      // Phones start with the few that answer a tap (and errors): toasts there cover the player.
      notifications: (() => {
        const phone = typeof window !== "undefined" && window.matchMedia("(max-width: 767px)").matches;
        return { enabled: true, errors: true, playback: true, downloads: true, activity: !phone, library: !phone };
      })(),
      mobileNavOpen: false,
      devicesOpen: false,
      menu: null,
      addToPlaylist: null,
      tagEditor: null,
      edit: null,
      confirm: null,
      albumView: "grid",
      albumSingles: false,
      listSorts: {},
      discoverMissing: "tracks",
      collapsed: {},
      setQueueOpen: (v) => set({ queueOpen: v }),
      toggleQueue: () => set({ queueOpen: !get().queueOpen }),
      setNowPlaying: (v) => set({ nowPlayingOpen: v }),
      setNowPlayingTab: (t) => set({ nowPlayingTab: t }),
      setLyricsRomaji: (v) => set({ lyricsRomaji: v }),
      setShareConnection: (v) => set({ shareConnection: v }),
      setUiScale: (v) => set({ uiScale: Math.min(2, Math.max(0.75, v)) }),
      setNotifications: (patch) => set((s) => ({ notifications: { ...s.notifications, ...patch } })),
      setMobileNav: (v) => set({ mobileNavOpen: v }),
      setDevicesOpen: (v) => set({ devicesOpen: v }),
      openMenu: (m) => set({ menu: m }),
      closeMenu: () => set({ menu: null }),
      openAddToPlaylist: (t) => set({ addToPlaylist: t }),
      openTagEditor: (t) => set({ tagEditor: t }),
      openEdit: (t) => set({ edit: t }),
      setConfirm: (c) => set({ confirm: c }),
      setAlbumView: (v) => set({ albumView: v }),
      setAlbumSingles: (v) => set({ albumSingles: v }),
      setListSort: (list, sort, order) => set({ listSorts: { ...get().listSorts, [list]: { sort, order } } }),
      setDiscoverMissing: (v) => set({ discoverMissing: v }),
      toggleCollapsed: (key) => set({ collapsed: { ...get().collapsed, [key]: !get().collapsed[key] } }),
    }),
    {
      name: "jammie-ui",
      partialize: (s) => ({ queueOpen: s.queueOpen, albumView: s.albumView, albumSingles: s.albumSingles, listSorts: s.listSorts, discoverMissing: s.discoverMissing, collapsed: s.collapsed, lyricsRomaji: s.lyricsRomaji, uiScale: s.uiScale, notifications: s.notifications, shareConnection: s.shareConnection }),
    },
  ),
);

/** In-app replacement for `window.confirm` (rendered by GlobalDialogs). */
export function confirmAction(opts: Omit<ConfirmRequest, "resolve">): Promise<boolean> {
  return new Promise((resolve) => {
    useUi.getState().confirm?.resolve(false);
    useUi.getState().setConfirm({ ...opts, resolve });
  });
}

export type AnySummary = TrackSummary | AlbumSummary | ArtistSummary;

/** Everything is sized in rem, so the root font size scales text, icons and spacing together. */
function applyUiScale(scale: number) {
  if (typeof document !== "undefined") document.documentElement.style.fontSize = scale === 1 ? "" : `${scale * 100}%`;
}
applyUiScale(useUi.getState().uiScale);
useUi.subscribe((s, prev) => {
  if (s.uiScale !== prev.uiScale) applyUiScale(s.uiScale);
});
