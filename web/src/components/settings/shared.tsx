import type { ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { SettingsPatch } from "@/api/types";
import { useAuth } from "@/stores/auth";

export function Card({ id, title, description, children }: { id: string; title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section id={id} className="mb-6 scroll-mt-20 rounded-2xl border border-line bg-surface p-5">
      <h2 className="text-lg font-bold">{title}</h2>
      {description ? <p className="mt-0.5 mb-4 text-sm text-muted">{description}</p> : <div className="mb-4" />}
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
