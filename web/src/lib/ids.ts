// ULID generation (Crockford base32, time-sortable) for client-generated ids.
const ENCODING = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

export function ulid(now: number = Date.now()): string {
  let time = "";
  let t = now;
  for (let i = 0; i < 10; i++) {
    time = ENCODING[t % 32] + time;
    t = Math.floor(t / 32);
  }
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  let rand = "";
  for (let i = 0; i < 16; i++) rand += ENCODING[bytes[i] % 32];
  return time + rand;
}

/** Unique id for queue entries. */
export function uid(): string {
  return ulid().slice(-12) + Math.random().toString(36).slice(2, 6);
}
