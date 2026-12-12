import { useEffect } from "react";
import { Route, Routes } from "react-router";
import { RefreshCw, WifiOff } from "lucide-react";
import { useAuth } from "@/stores/auth";
import { initAudio } from "@/audio/bridge";
import { startWebsocket } from "@/api/ws";
import { initSync } from "@/offline/sync";
import { loadDownloadState, refreshPins } from "@/offline/downloads";
import { AppShell } from "@/components/layout/AppShell";
import { useShortcuts } from "@/components/layout/useShortcuts";
import { Button, Spinner } from "@/components/ui/Button";
import { LoginPage, SetupPage } from "@/pages/Auth";
import { HomePage } from "@/pages/Home";
import { ArtistsPage } from "@/pages/Artists";
import { AlbumsPage } from "@/pages/Albums";
import { SongsPage } from "@/pages/Songs";
import { ArtistPage } from "@/pages/Artist";
import { AlbumPage } from "@/pages/Album";
import { TrackPage } from "@/pages/Track";
import { GenrePage, GenresPage } from "@/pages/Genres";
import { TagPage, TagsPage } from "@/pages/Tags";
import { PlaylistsPage } from "@/pages/Playlists";
import { PlaylistPage } from "@/pages/Playlist";
import { SearchPage } from "@/pages/Search";
import { RemoteAlbumPage, RemoteArtistPage } from "@/pages/Remote";
import { RadioPage } from "@/pages/Radio";
import { DiscoverPage } from "@/pages/Discover";
import { StatsPage } from "@/pages/Stats";
import { HistoryPage } from "@/pages/History";
import { ActivityPage } from "@/pages/Activity";
import { ImportPage } from "@/pages/Import";
import { ReviewPage } from "@/pages/Review";
import { DuplicatesPage } from "@/pages/Duplicates";
import { DownloadsPage } from "@/pages/Downloads";
import { SettingsPage } from "@/pages/Settings";
import { NotFoundPage } from "@/pages/NotFound";

let servicesStarted = false;

/** Start background services once the user is signed in (also in offline mode). */
function startServices() {
  if (servicesStarted) return;
  servicesStarted = true;
  initAudio();
  startWebsocket();
  void initSync();
  void loadDownloadState().then(() => refreshPins());
}

export function App() {
  const status = useAuth((s) => s.status);
  useEffect(() => {
    void useAuth.getState().bootstrap();
  }, []);
  useEffect(() => {
    if (status === "authed") startServices();
  }, [status]);

  if (status === "loading")
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner className="size-6" />
      </div>
    );
  if (status === "setup") return <SetupPage />;
  if (status === "login") return <LoginPage />;
  if (status === "unreachable") return <Unreachable />;
  return <AuthedApp />;
}

function AuthedApp() {
  useShortcuts();
  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route index element={<HomePage />} />
        <Route path="search" element={<SearchPage />} />
        <Route path="discover" element={<DiscoverPage />} />
        <Route path="radio" element={<RadioPage />} />
        <Route path="artists" element={<ArtistsPage />} />
        <Route path="artists/:id" element={<ArtistPage />} />
        <Route path="albums" element={<AlbumsPage />} />
        <Route path="albums/:id" element={<AlbumPage />} />
        <Route path="songs" element={<SongsPage />} />
        <Route path="tracks/:id" element={<TrackPage />} />
        <Route path="genres" element={<GenresPage />} />
        <Route path="genres/:id" element={<GenrePage />} />
        <Route path="tags" element={<TagsPage />} />
        <Route path="tags/:id" element={<TagPage />} />
        <Route path="playlists" element={<PlaylistsPage />} />
        <Route path="playlists/:id" element={<PlaylistPage />} />
        <Route path="remote/:provider/albums/:id" element={<RemoteAlbumPage />} />
        <Route path="remote/:provider/artists/:id" element={<RemoteArtistPage />} />
        <Route path="downloads" element={<DownloadsPage />} />
        <Route path="stats" element={<StatsPage />} />
        <Route path="history" element={<HistoryPage />} />
        <Route path="activity" element={<ActivityPage />} />
        <Route path="import" element={<ImportPage />} />
        <Route path="review" element={<ReviewPage />} />
        <Route path="duplicates" element={<DuplicatesPage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="settings/:section" element={<SettingsPage />} />
        <Route path="*" element={<NotFoundPage />} />
      </Route>
    </Routes>
  );
}

function Unreachable() {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-4 p-6 text-center">
      <WifiOff className="size-10 text-white/40" />
      <h1 className="text-2xl font-bold">Can't reach the Jammie server</h1>
      <p className="max-w-sm text-sm text-muted">
        Check your connection. Once you've signed in on this device, Jammie also works offline with your downloaded music.
      </p>
      <Button variant="primary" icon={<RefreshCw className="size-4" />} onClick={() => void useAuth.getState().bootstrap()}>
        Retry
      </Button>
    </div>
  );
}
