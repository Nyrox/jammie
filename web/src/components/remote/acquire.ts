import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import type { AcquireKind, RemoteProvider } from "@/api/types";
import { providerLabel } from "@/lib/format";
import { navigateTo } from "@/lib/nav";

/** Queue a download into the library; progress shows up in Activity. */
export async function acquire(provider: RemoteProvider, kind: AcquireKind, id: string, title: string, targetAlbumId?: string): Promise<string | null> {
  try {
    const { job_id } = await api.acquire.item({ provider, kind, id, ...(targetAlbumId ? { target_album_id: targetAlbumId } : {}) });
    toast.success(`Downloading “${title}”`, {
      description: `From ${providerLabel(provider)} — follow progress in Activity.`,
      action: { label: "Activity", onClick: () => navigateTo("/activity") },
    });
    return job_id;
  } catch (e) {
    toast.error(`Download failed: ${errorMessage(e)}`);
    return null;
  }
}

export async function acquireUrl(url: string): Promise<string | null> {
  try {
    const { job_id } = await api.acquire.url({ url });
    toast.success("Download queued", { description: "Follow progress in Activity." });
    return job_id;
  } catch (e) {
    toast.error(`Download failed: ${errorMessage(e)}`);
    return null;
  }
}
