import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Activity as ActivityIcon, Ban, CheckCircle2, ChevronDown, ChevronRight, Clock, Loader2, RotateCcw, Trash2, XCircle } from "lucide-react";
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { Job, JobStatus } from "@/api/types";
import { formatDateTime, relativeTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useJobs } from "@/stores/jobs";
import { useOffline } from "@/stores/net";
import { useInfiniteList } from "@/components/library/useInfiniteList";
import { Button, IconButton } from "@/components/ui/Button";
import { Empty, ErrorState, Loading, PageHeader, ProgressBar, Tabs } from "@/components/ui/Misc";

type Filter = "all" | "active" | "failed" | "done";
const STATUS: Record<Filter, string | undefined> = { all: undefined, active: "queued,running", failed: "failed,cancelled", done: "done" };

function StatusIcon({ s }: { s: JobStatus }) {
  switch (s) {
    case "queued":
      return <Clock className="size-4 text-muted" aria-label="Queued" />;
    case "running":
      return <Loader2 className="size-4 animate-spin text-accent" aria-label="Running" />;
    case "done":
      return <CheckCircle2 className="size-4 text-emerald-400" aria-label="Done" />;
    case "failed":
      return <XCircle className="size-4 text-red-400" aria-label="Failed" />;
    case "cancelled":
      return <Ban className="size-4 text-muted" aria-label="Cancelled" />;
  }
}

export function ActivityPage() {
  const offline = useOffline();
  const qc = useQueryClient();
  const [filter, setFilter] = useState<Filter>("all");
  const params = { status: STATUS[filter], roots: true, limit: 50 };
  const list = useInfiniteList(qk.jobs(params), (cursor) => api.jobs.list({ ...params, cursor }), !offline);
  const live = useJobs((s) => s.jobs);
  const setMany = useJobs((s) => s.setMany);
  useEffect(() => {
    if (list.items.length) setMany(list.items.filter((j) => j.status === "queued" || j.status === "running"));
  }, [list.items, setMany]);

  const jobs = useMemo(() => {
    const merged = new Map<string, Job>();
    for (const j of list.items) merged.set(j.id, live[j.id] && live[j.id].updated_at >= j.updated_at ? live[j.id] : j);
    // Jobs announced over the websocket that the list hasn't fetched yet.
    for (const j of Object.values(live)) {
      if (j.parent_id || merged.has(j.id)) continue;
      if (STATUS[filter] && !STATUS[filter]!.split(",").includes(j.status)) continue;
      merged.set(j.id, j);
    }
    return [...merged.values()].sort((a, b) => b.created_at - a.created_at);
  }, [list.items, live, filter]);

  const clear = async () => {
    try {
      await api.jobs.clearFinished();
      void qc.invalidateQueries({ queryKey: ["jobs"] });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  if (offline) return <Empty icon={<ActivityIcon className="size-10" />} title="Activity needs a connection" />;
  return (
    <div>
      <PageHeader
        title="Activity"
        subtitle="Imports, downloads, metadata lookups and other background work."
        actions={
          <Button variant="ghost" icon={<Trash2 className="size-4" />} onClick={() => void clear()}>
            Clear finished
          </Button>
        }
      >
        <Tabs
          value={filter}
          onChange={setFilter}
          tabs={[
            { value: "all", label: "All" },
            { value: "active", label: "Active" },
            { value: "failed", label: "Failed" },
            { value: "done", label: "Done" },
          ]}
        />
      </PageHeader>
      {list.query.isPending && <Loading />}
      {list.query.isError && <ErrorState error={list.query.error} retry={() => void list.query.refetch()} />}
      {!list.query.isPending && jobs.length === 0 && <Empty icon={<ActivityIcon className="size-10" />} title="Nothing here" />}
      <ul className="space-y-2">
        {jobs.map((j) => (
          <JobCard key={j.id} job={j} />
        ))}
      </ul>
      {list.query.hasNextPage && (
        <div className="mt-4 flex justify-center">
          <Button loading={list.query.isFetchingNextPage} onClick={list.loadMore}>
            Load more
          </Button>
        </div>
      )}
    </div>
  );
}

function JobCard({ job, child }: { job: Job; child?: boolean }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const live = useJobs((s) => s.jobs[job.id]);
  const j = live && live.updated_at >= job.updated_at ? live : job;
  const children = useQuery({
    queryKey: qk.jobChildren(j.id),
    queryFn: () => api.jobs.children(j.id),
    enabled: open,
    refetchInterval: open && (j.status === "running" || j.status === "queued") ? 3000 : false,
  });
  const active = j.status === "queued" || j.status === "running";
  const counts = j.children;
  const total = counts ? counts.queued + counts.running + counts.done + counts.failed + counts.cancelled : 0;
  const act = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
      void qc.invalidateQueries({ queryKey: ["jobs"] });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  return (
    <li className={cn("rounded-xl border border-line", child ? "bg-transparent" : "bg-surface")}>
      <div className="flex items-start gap-3 p-3">
        <div className="mt-0.5">
          <StatusIcon s={j.status} />
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2">
            <span dir="auto" className="truncate text-sm font-medium">
              {j.title}
            </span>
            <span className="font-mono text-[11px] text-faint">{j.kind}</span>
          </div>
          <div className="text-xs text-muted" title={formatDateTime(j.created_at)}>
            {j.status === "running" && j.started_at ? `started ${relativeTime(j.started_at)}` : j.finished_at ? `${j.status} ${relativeTime(j.finished_at)}` : `queued ${relativeTime(j.created_at)}`}
            {j.attempts > 1 ? ` · attempt ${j.attempts}` : ""}
            {counts && total > 0
              ? ` · ${counts.done}/${total} done${counts.failed ? `, ${counts.failed} failed` : ""}${counts.running ? `, ${counts.running} running` : ""}`
              : ""}
          </div>
          {active && (
            <div className="mt-2 flex items-center gap-3">
              <ProgressBar value={counts && total ? (counts.done + counts.failed + counts.cancelled) / total : j.progress} className="flex-1" />
              {j.progress_text && <span className="shrink-0 text-xs text-muted">{j.progress_text}</span>}
            </div>
          )}
          {j.error && (
            <p dir="auto" className="mt-1 text-xs break-words text-red-300">
              {j.error}
            </p>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {active && (
            <IconButton size="sm" label="Cancel" onClick={() => void act(() => api.jobs.cancel(j.id))}>
              <Ban className="size-4" />
            </IconButton>
          )}
          {(j.status === "failed" || j.status === "cancelled") && (
            <IconButton size="sm" label="Retry" onClick={() => void act(() => api.jobs.retry(j.id))}>
              <RotateCcw className="size-4" />
            </IconButton>
          )}
          {total > 0 && (
            <IconButton size="sm" label={open ? "Hide steps" : "Show steps"} aria-expanded={open} onClick={() => setOpen(!open)}>
              {open ? <ChevronDown className="size-4" /> : <ChevronRight className="size-4" />}
            </IconButton>
          )}
        </div>
      </div>
      {open && (
        <div className="border-t border-line p-2 pl-8">
          {children.isPending && <Loading className="py-4" />}
          <ul className="space-y-1">
            {children.data?.map((c) => (
              <JobCard key={c.id} job={c} child />
            ))}
          </ul>
        </div>
      )}
    </li>
  );
}
