import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteTrack } from "@/api/types";

const track = vi.fn();
vi.mock("@/api/endpoints", () => ({ api: { remote: { track: (...a: unknown[]) => track(...a) } } }));

const { parseHandoff, playHandoff, fallbackTrack } = await import("./youtubeHandoff");
const { usePlayer } = await import("@/stores/player");

const queued = () => usePlayer.getState().queue.items.map((e) => e.remote!.title);

describe("parseHandoff", () => {
  it("keeps valid, distinct video ids and clamps the start", () => {
    const h = parseHandoff({
      type: "jammie-open",
      nonce: "n",
      start: 9,
      items: [{ id: "dQw4w9WgXcQ", title: " Song " }, { id: "not-an-id" }, { id: "dQw4w9WgXcQ" }, { id: "abcdefghijk", durationMs: -1 }],
    });
    expect(h).toEqual({ nonce: "n", start: 1, items: [{ id: "dQw4w9WgXcQ", title: "Song" }, { id: "abcdefghijk" }] });
  });

  it("ignores other messages and empty lists", () => {
    expect(parseHandoff({ type: "jammie-extension" })).toBeNull();
    expect(parseHandoff({ type: "jammie-open", nonce: "n", items: [{ id: "x" }] })).toBeNull();
    expect(parseHandoff(null)).toBeNull();
  });
});

describe("playHandoff", () => {
  beforeEach(() => {
    track.mockReset();
    usePlayer.getState().clear();
  });

  it("replaces the queue in order, starting at the given song, with the page's names for unknown videos", async () => {
    track.mockImplementation(async (_p: string, id: string) => {
      if (id === "bbbbbbbbbbb") throw new Error("not found");
      return { provider: "youtube", id, title: `YTM ${id[0]}`, artist: "A", artists: ["A"], streamable: true } as RemoteTrack;
    });
    usePlayer.getState().playRemote([fallbackTrack({ id: "zzzzzzzzzzz", title: "Old" })]);
    await playHandoff([{ id: "aaaaaaaaaaa" }, { id: "bbbbbbbbbbb", title: "Page title", artist: "Band - Topic" }, { id: "ccccccccccc" }], 1);
    expect(queued()).toEqual(["YTM a", "Page title", "YTM c"]);
    const q = usePlayer.getState().queue;
    expect(q.items[q.index].remote!.artist).toBe("Band");
    expect(usePlayer.getState().playing).toBe(true);
  });
});
