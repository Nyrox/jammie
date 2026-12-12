import { create } from "zustand";
import type { Job } from "@/api/types";

interface JobsStore {
  jobs: Record<string, Job>;
  upsert(job: Job): void;
  setMany(jobs: Job[]): void;
  remove(id: string): void;
  activeCount(): number;
}

export const useJobs = create<JobsStore>()((set, get) => ({
  jobs: {},
  upsert: (job) => set({ jobs: { ...get().jobs, [job.id]: job } }),
  setMany: (jobs) => {
    const map = { ...get().jobs };
    for (const j of jobs) map[j.id] = j;
    set({ jobs: map });
  },
  remove: (id) => {
    const map = { ...get().jobs };
    delete map[id];
    set({ jobs: map });
  },
  activeCount: () =>
    Object.values(get().jobs).filter((j) => !j.parent_id && (j.status === "queued" || j.status === "running")).length,
}));
