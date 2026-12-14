/** The preset can't be used (as opposed to a network problem): remember it and skip it. */
export class PresetUnusableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PresetUnusableError";
  }
}

/** Bump when preset conversion changes, so cached conversions and failures are redone. */
export const CONVERTER_VERSION = 1;
