import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RadioTrack, RemoteTrack, TrackSummary } from "@/api/types";

const generate = vi.fn();
const resolveTrack = vi.fn();
vi.mock("@/api/endpoints", () => ({
  api: { radio: { generate: (...a: unknown[]) => generate(...a) }, remote: { resolveTrack: (...a: unknown[]) => resolveTrack(...a) } },
}));

const { startRadio } = await import("./playback");
const { usePlayer, entryFromTrack, entryFromRemote } = await import("@/stores/player");

const track = (id: string, title = id): TrackSummary => ({ id, title, artist_credit: "A", artists: [{ id: "a", name: "A" }] }) as TrackSummary;
const remote = (id: string, title: string, streamable = true): RemoteTrack =>
  ({ provider: "youtube", id, title, artist: "A", artists: ["A"], streamable, library_track_id: null }) as unknown as RemoteTrack;
const lib = (t: TrackSummary): RadioTrack => ({ track: t, remote: null, score: 1, reasons: [] });
const rem = (r: RemoteTrack): RadioTrack => ({ track: null, remote: r, score: 1, reasons: [] });

const queued = () => usePlayer.getState().queue.items.map((e) => e.track_id ?? `${e.remote!.provider}:${e.remote!.id}`);

describe("startRadio from a song", () => {
  beforeEach(() => {
    generate.mockReset();
    resolveTrack.mockReset();
    usePlayer.getState().clear();
  });

  it("plays the song first, even when the radio left it out, and only once", async () => {
    const seed = track("s", "Seed");
    generate.mockResolvedValue({ title: "Seed radio", tracks: [lib(track("x")), lib(seed), rem(remote("y1", "Seed (Remastered)")), lib(track("z"))] });
    await startRadio([{ kind: "track", id: "s" }], {}, "Seed", seed);
    expect(queued()).toEqual(["s", "x", "z"]);
    expect(usePlayer.getState().queue.index).toBe(0);
  });

  it("keeps the song going when it is already playing", async () => {
    const seed = track("s", "Seed");
    usePlayer.getState().rememberTracks([seed]);
    usePlayer.getState().playEntries([entryFromTrack(track("before")), entryFromTrack(seed), entryFromTrack(track("after"))], 1);
    const s = usePlayer.getState();
    const uid = s.queue.items[1].uid;
    const nonce = s.restartNonce;
    usePlayer.getState().setPosition(42_000);
    generate.mockResolvedValue({ title: "Seed radio", tracks: [lib(track("x")), lib(track("z"))] });
    await startRadio([{ kind: "track", id: "s" }], {}, "Seed", seed);
    const after = usePlayer.getState();
    expect(queued()).toEqual(["s", "x", "z"]);
    expect(after.queue.index).toBe(0);
    expect(after.queue.items[0].uid).toBe(uid);
    expect(after.restartNonce).toBe(nonce);
    expect(after.positionMs).toBe(42_000);
    expect(after.context).toEqual({ kind: "radio", id: "track:s" });
  });

  it("recognises a playing online copy of the song", async () => {
    const yt = remote("y1", "Seed");
    usePlayer.getState().playEntries([entryFromRemote(yt)], 0);
    const uid = usePlayer.getState().queue.items[0].uid;
    generate.mockResolvedValue({ title: "Seed radio", tracks: [lib(track("x"))] });
    await startRadio([{ kind: "track", id: "s" }], {}, "Seed", track("s", "Seed"));
    expect(queued()).toEqual(["youtube:y1", "x"]);
    expect(usePlayer.getState().queue.items[0].uid).toBe(uid);
  });

  it("leads an unstreamable online song with a copy that streams", async () => {
    const spotify = { ...remote("sp1", "Seed", false), provider: "spotify" } as RemoteTrack;
    const copy = remote("y1", "Seed");
    resolveTrack.mockResolvedValue([{ track: copy }]);
    generate.mockResolvedValue({ title: "Seed radio", tracks: [rem(remote("y2", "Other"))] });
    await startRadio([], { similar_to: [{ title: "Seed", artist: "A" }] }, "Seed", spotify);
    expect(queued()).toEqual(["youtube:y1", "youtube:y2"]);
  });
});
