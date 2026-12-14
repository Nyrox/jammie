// MilkDrop `.milk` → Butterchurn preset (WebAssembly mode), in the browser.
//
// Equations stay EEL source (Butterchurn compiles them with eel-wasm when the preset loads). HLSL
// shaders are translated to GLSL with hlslparser-js, after working around its operator bug (see
// hlslParens.ts), and MilkDrop's per-pixel inputs are passed into the translated function.
// Runs in a worker (convert.worker.ts) so the UI stays smooth.
import { prepareShader, processUnOptimizedShader, splitPreset } from "milkdrop-preset-utils";
import { convertHLSLShader } from "hlslparser-js";
import { PresetUnusableError } from "./common";
import { parenthesizeHlsl } from "./hlslParens";
import type { ButterchurnPreset } from "./presets";

/** Textures Butterchurn provides; presets sampling others (custom image files) can't render. */
const BUILTIN_SAMPLERS = new Set(
  "main fw_main fc_main pw_main pc_main noise_lq noise_lq_lite noise_mq noise_hq noisevol_lq noisevol_hq pw_noise_lq blur1 blur2 blur3".split(" "),
);

/** The custom textures a shader samples, if any. */
export function customTextures(hlsl: string): string[] {
  const out = new Set<string>();
  for (const m of hlsl.matchAll(/\bsampler(?:2D|3D)?\s+sampler_(\w+)/g)) {
    if (!BUILTIN_SAMPLERS.has(m[1].toLowerCase())) out.add(m[1]);
  }
  return [...out];
}

/**
 * hlslparser emits the shader body as a function called from Butterchurn's main(). MilkDrop's
 * per-pixel inputs (rad, ang, uv_orig, and hue_shader in the composite shader) are locals of that
 * main() in Butterchurn 3, so hand them to the function as parameters.
 */
export function passLocals(glsl: string, kind: "warp" | "comp"): string {
  const params = ["vec2 uv_orig", "float rad", "float ang", ...(kind === "comp" ? ["vec3 hue_shader"] : [])];
  const names = params.map((p) => p.split(" ")[1]);
  const sig = "vec4 main_shader_sentinel(vec2 uv) {";
  const call = "main_shader_sentinel(uv);";
  if (!glsl.includes(sig) || !glsl.includes(call)) return glsl;
  return glsl.replace(sig, `vec4 main_shader_sentinel(vec2 uv, ${params.join(", ")}) {`).replace(call, `main_shader_sentinel(uv, ${names.join(", ")});`);
}

async function shader(src: string, kind: "warp" | "comp"): Promise<string> {
  if (!src || !src.trim()) return "";
  const textures = customTextures(src);
  if (textures.length) throw new PresetUnusableError(`needs textures Butterchurn doesn't have (${textures.join(", ")})`);
  const main = "main_shader_sentinel";
  const full = parenthesizeHlsl(prepareShader(src)).replace("float4 shader_body (", `float4 ${main} (`);
  let out: string;
  try {
    out = await convertHLSLShader(full, main, "fs");
  } catch (e) {
    throw new PresetUnusableError(`${kind} shader: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (typeof out !== "string" || !out.trim() || out.includes("parsing failed")) throw new PresetUnusableError(`${kind} shader didn't translate`);
  return passLocals(processUnOptimizedShader(out), kind);
}

type Eq = { baseVals: Record<string, number> };
const enabled = (o: Eq | undefined) => !!o?.baseVals && o.baseVals.enabled !== 0 && o.baseVals.enabled !== undefined;

export async function convertMilk(text: string): Promise<ButterchurnPreset> {
  let parts;
  try {
    parts = splitPreset(text);
  } catch (e) {
    throw new PresetUnusableError(`not a MilkDrop preset (${e instanceof Error ? e.message : String(e)})`);
  }
  if (!parts?.baseVals || typeof parts.baseVals !== "object") throw new PresetUnusableError("not a MilkDrop preset");
  const preset: ButterchurnPreset = {
    version: parts.presetVersion || 2,
    baseVals: parts.baseVals,
    init_eqs_eel: (parts.presetInit || "").trim(),
    frame_eqs_eel: (parts.perFrame || "").trim(),
    pixel_eqs_eel: (parts.perVertex || "").trim(),
    // Disabled shapes/waves only need their base values.
    shapes: (parts.shapes || []).map((s) =>
      enabled(s)
        ? { baseVals: s.baseVals, init_eqs_eel: s.init_eqs_str || "", frame_eqs_eel: s.frame_eqs_str || "" }
        : { baseVals: { enabled: 0 }, init_eqs_eel: "", frame_eqs_eel: "" },
    ),
    waves: (parts.waves || []).map((w) =>
      enabled(w)
        ? { baseVals: w.baseVals, init_eqs_eel: w.init_eqs_str || "", frame_eqs_eel: w.frame_eqs_str || "", point_eqs_eel: w.point_eqs_str || "" }
        : { baseVals: { enabled: 0 }, init_eqs_eel: "", frame_eqs_eel: "", point_eqs_eel: "" },
    ),
    warp: await shader(parts.warp, "warp"),
    comp: await shader(parts.comp, "comp"),
  };
  return preset;
}
