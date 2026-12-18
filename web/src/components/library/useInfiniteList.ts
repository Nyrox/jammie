import { useCallback, useMemo, useState } from "react";
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router";
import type { Page, SortOrder } from "@/api/types";
import { naturalOrder } from "@/lib/sortOrder";
import { useUi } from "@/stores/ui";

/** Cursor-paginated list backed by TanStack infinite queries. */
export function useInfiniteList<T>(
  key: readonly unknown[],
  fetchPage: (cursor: string | undefined, signal: AbortSignal) => Promise<Page<T>>,
  enabled = true,
) {
  const q = useInfiniteQuery({
    queryKey: key,
    queryFn: ({ pageParam, signal }) => fetchPage(pageParam, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
    // A new filter or sort keeps the current list (and its count) up until the new one arrives.
    placeholderData: keepPreviousData,
    enabled,
  });
  const items = useMemo(() => q.data?.pages.flatMap((p) => p.items) ?? [], [q.data]);
  const total = q.data?.pages[0]?.total ?? null;
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = q;
  const loadMore = useCallback(() => {
    if (hasNextPage && !isFetchingNextPage) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage]);
  return { query: q, items, total, loadMore };
}

/**
 * List state (sort, order, filter, letter) kept in the URL so back/forward restores it. Without a
 * sort in the URL the list opens with the last sort picked on it (remembered per device under
 * `list`), else `defaultSort`; a sort without an order starts in its natural direction.
 */
export function useListParams<S extends string>(list: string, defaultSort: S) {
  const [params, setParams] = useSearchParams();
  const remembered = useUi((st) => st.listSorts[list]);
  const urlSort = params.get("sort") as S | null;
  const sort = urlSort ?? (remembered?.sort as S | undefined) ?? defaultSort;
  const order =
    (params.get("order") as SortOrder | null) ?? (!urlSort && remembered?.sort === sort ? remembered.order : naturalOrder(sort));
  const q = params.get("q") ?? "";
  const letter = params.get("letter");
  // Stable random seed per visit so pages of `sort=random` line up.
  const [seed, setSeed] = useState(() => Math.floor(Math.random() * 2 ** 31));
  const update = useCallback(
    (patch: Record<string, string | null>) => {
      setParams(
        (prev) => {
          const next = new URLSearchParams(prev);
          for (const [k, v] of Object.entries(patch)) {
            if (v === null || v === "") next.delete(k);
            else next.set(k, v);
          }
          return next;
        },
        { replace: true },
      );
    },
    [setParams],
  );
  return {
    sort,
    order,
    q,
    letter,
    seed,
    reshuffle: () => setSeed(Math.floor(Math.random() * 2 ** 31)),
    setSort: (s: S, o: SortOrder) => {
      useUi.getState().setListSort(list, s, o);
      update({ sort: s, order: o, letter: null });
    },
    setQ: (v: string) => update({ q: v || null }),
    setLetter: (l: string | null) => update({ letter: l }),
  };
}
