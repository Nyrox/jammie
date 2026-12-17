import { Ban } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk, queryClient } from "@/api/queryClient";
import type { MenuItem } from "@/stores/ui";
const toast = toastFor("library");

function refresh() {
  void queryClient.invalidateQueries({ queryKey: qk.recArtists });
  void queryClient.invalidateQueries({ queryKey: ["rec-songs"] });
}

/** "Don't recommend this again" for an artist, or one of its songs. Undo in the toast. */
export async function notInterested(artist: string, title?: string): Promise<void> {
  const label = title ? `“${title}”` : artist;
  try {
    await api.recommendations.notInterested({ artist, title });
    refresh();
    toast(`Won't recommend ${label} again`, {
      action: {
        label: "Undo",
        onClick: () => {
          void api.recommendations.notInterested({ artist, title, undo: true }).then(refresh, (e) => toast.error(errorMessage(e)));
        },
      },
    });
  } catch (e) {
    toast.error(errorMessage(e));
  }
}

/** Menu items for a recommended song: not this song, or not this artist. */
export function notInterestedSongItems(artist: string, title: string): MenuItem[] {
  return [
    { separator: true },
    { label: "Don't recommend this song again", icon: <Ban className="size-4" />, onSelect: () => void notInterested(artist, title) },
    { label: `Don't recommend ${artist} again`, icon: <Ban className="size-4" />, onSelect: () => void notInterested(artist) },
  ];
}

/** Menu items for a recommended artist. */
export function notInterestedArtistItems(artist: string): MenuItem[] {
  return [{ label: "Don't recommend this artist again", icon: <Ban className="size-4" />, onSelect: () => void notInterested(artist) }];
}
