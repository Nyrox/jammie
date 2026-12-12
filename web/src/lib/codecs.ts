// Which codecs this browser can decode — sent to the server so it transcodes when needed.
const CANDIDATES: [string, string[]][] = [
  ["opus", ['audio/ogg; codecs="opus"', 'audio/webm; codecs="opus"']],
  ["aac", ['audio/mp4; codecs="mp4a.40.2"', "audio/aac"]],
  ["mp3", ["audio/mpeg"]],
  ["flac", ["audio/flac", 'audio/ogg; codecs="flac"']],
  ["vorbis", ['audio/ogg; codecs="vorbis"']],
  ["alac", ['audio/mp4; codecs="alac"']],
  ["wav", ['audio/wav; codecs="1"']],
];

let cached: string[] | null = null;

export function supportedCodecs(): string[] {
  if (cached) return cached;
  if (typeof Audio === "undefined") return (cached = ["mp3", "aac"]);
  const a = new Audio();
  cached = CANDIDATES.filter(([, types]) => types.some((t) => a.canPlayType(t) !== "")).map(([c]) => c);
  if (cached.length === 0) cached = ["mp3"];
  return cached;
}
