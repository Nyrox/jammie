import type { ReactNode } from "react";
import { InfoTip } from "@/components/ui/InfoTip";
import { useQueryClient } from "@tanstack/react-query";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { SettingsPatch } from "@/api/types";
import { useAuth } from "@/stores/auth";
const toast = toastFor("library");

export function Card({ id, title, description, children }: { id: string; title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section id={id} className="mb-6 scroll-mt-20 rounded-2xl border border-line bg-surface p-5">
      <div className="mb-4 flex items-center gap-2">
        <h2 className="text-lg font-bold">{title}</h2>
        {typeof description === "string" && <InfoTip text={description} />}
      </div>
      {description && typeof description !== "string" && <p className="-mt-3 mb-4 text-sm text-muted">{description}</p>}
      {children}
    </section>
  );
}

/** PATCH /settings, update the cached settings and the server features, toast the result. */
export function useSaveSettings() {
  const qc = useQueryClient();
  return async (patch: SettingsPatch, ok = "Saved"): Promise<boolean> => {
    try {
      const s = await api.settings.patch(patch);
      qc.setQueryData(qk.settings, s);
      void useAuth.getState().refreshServer();
      toast.success(ok);
      return true;
    } catch (e) {
      toast.error(errorMessage(e));
      return false;
    }
  };
}
