import { useEffect, useState } from "react";
import { Route, Routes } from "react-router";
import { RefreshCw, WifiOff } from "lucide-react";
import { useAuth } from "@/stores/auth";
import { initAudio } from "@/audio/bridge";
import { startWebsocket } from "@/api/ws";
import { initSync } from "@/offline/sync";
import { loadDownloadState, refreshPins } from "@/offline/downloads";
import { AppShell } from "@/components/layout/AppShell";
import { useShortcuts } from "@/components/layout/useShortcuts";
import { useYoutubeHandoff } from "@/lib/youtubeHandoff";
import { useQueueMatching } from "@/lib/songMatch";
import { Button, Spinner } from "@/components/ui/Button";
import { InfoTip } from "@/components/ui/InfoTip";
import { LoginPage, SetupPage } from "@/pages/Auth";
import { ServerSetup } from "@/pages/ServerSetup";
import { isNative, serverOrigin } from "@/lib/native";
import { initBackButton } from "@/lib/backButton";
import { startConnectionSharing } from "@/lib/relay";
import { useBackClose } from "@/lib/backStack";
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
import { DiscoverPage } from "@/pages/Discover";
import { LibraryPage } from "@/pages/Library";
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
  initBackButton();
  startConnectionSharing();
  startWebsocket();
  void initSync();
  void loadDownloadState().then(() => refreshPins());
}

export function App() {
  const status = useAuth((s) => s.status);
  const needsServer = isNative && !serverOrigin();
  useEffect(() => {
    if (!needsServer) void useAuth.getState().bootstrap();
  }, [needsServer]);
  useEffect(() => {
    if (status === "authed") startServices();
  }, [status]);
  if (needsServer) return <ServerSetup />;
  return <AppForStatus status={status} />;
}

function AppForStatus({ status }: { status: ReturnType<typeof useAuth.getState>["status"] }) {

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
  useYoutubeHandoff();
  useQueueMatching();
  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route index element={<HomePage />} />
        <Route path="search" element={<SearchPage />} />
        <Route path="discover" element={<DiscoverPage />} />
        <Route path="library" element={<LibraryPage />} />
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
  const [change, setChange] = useState(false);
  useBackClose(change, () => setChange(false));
  if (change) return <ServerSetup onCancel={() => setChange(false)} />;
  return (
    <div className="flex h-full flex-col items-center justify-center gap-4 p-6 text-center">
      <WifiOff className="size-10 text-white/40" />
      <h1 className="flex items-center gap-2 text-2xl font-bold">
        Can't reach the Jammie server
        <InfoTip text="Check your connection. Once you've signed in on this device, Jammie also works offline with your downloaded music." />
      </h1>
      <Button variant="primary" icon={<RefreshCw className="size-4" />} onClick={() => void useAuth.getState().bootstrap()}>
        Retry
      </Button>
      {isNative && (
        <Button variant="ghost" onClick={() => setChange(true)}>
          Change server
        </Button>
      )}
    </div>
  );
}
