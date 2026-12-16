import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import type { AcquireKind, RemoteProvider } from "@/api/types";
import { providerLabel } from "@/lib/format";
import { navigateTo } from "@/lib/nav";
import { useJobs } from "@/stores/jobs";

/** Say when a download the user started fails for good (it runs in the background). */
function reportFailure(jobId: string, title: string) {
  const unsubscribe = useJobs.subscribe((st) => {
    const j = st.jobs[jobId];
    if (!j) return;
    if (j.status === "failed") {
      unsubscribe();
      toast.error(`Couldn't download “${title}”`, {
        description: j.error?.replace(/^upstream error \([^)]*\): (ERROR: )?/, "").slice(0, 160) ?? undefined,
        action: { label: "Activity", onClick: () => navigateTo("/activity") },
      });
    } else if (j.status === "done" || j.status === "cancelled") unsubscribe();
  });
}

/** Queue a download into the library; progress shows up in Activity. */
export async function acquire(provider: RemoteProvider, kind: AcquireKind, id: string, title: string, targetAlbumId?: string): Promise<string | null> {
  try {
    const { job_id } = await api.acquire.item({ provider, kind, id, ...(targetAlbumId ? { target_album_id: targetAlbumId } : {}) });
    // Kept on phones too (jm-keep): the answer to the tap.
    toast.success(`Downloading “${title}”`, {
      className: "jm-keep",
      duration: 2500,
      description: `From ${providerLabel(provider)} — follow progress in Activity.`,
      action: { label: "Activity", onClick: () => navigateTo("/activity") },
    });
    reportFailure(job_id, title);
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
