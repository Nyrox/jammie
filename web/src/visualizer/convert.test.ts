// @vitest-environment node
import { describe, expect, it } from "vitest";
import { PresetUnusableError } from "./common";
import { convertMilk, customTextures, passLocals } from "./convert";

const milk = (extra = "") => `[preset00]
fRating=3.000000
zoom=1.010000
wave_r=0.500000
per_frame_1=zoom = 1 + 0.1*sin(time);
per_pixel_1=rot = 0.01*rad;
shapecode_0_enabled=1
shapecode_0_sides=4
shape_0_per_frame1=x = 0.5 + 0.1*sin(time);
wavecode_0_enabled=0
warp_1=\`shader_body {
warp_2=\`  ret = tex2D(sampler_main, uv).xyz*0.9 + GetBlur1(uv)*0.1 - 0.01;
warp_3=\`  ret *= 1 - rad*0.1;
warp_4=\`}
comp_1=\`shader_body {
comp_2=\`  ret = tex2D(sampler_main, uv).xyz*hue_shader;
comp_3=\`}
${extra}`;

describe("convertMilk", () => {
  it("converts equations and shaders for Butterchurn's WebAssembly mode", async () => {
    const p = await convertMilk(milk());
    expect(p.baseVals.zoom).toBeCloseTo(1.01);
    expect(p.frame_eqs_eel).toContain("zoom = 1 + 0.1*sin(time);");
    expect(p.pixel_eqs_eel).toContain("rot = 0.01*rad;");
    expect((p.shapes[0] as { frame_eqs_eel: string }).frame_eqs_eel).toContain("x = 0.5");
    expect((p.waves[0] as { baseVals: object }).baseVals).toEqual({ enabled: 0 });
    // The operator chain survived translation (hlslparser-js would turn it into &&).
    expect(p.warp).not.toMatch(/bool\s*\(/);
    expect(p.warp).toContain("main_shader_sentinel(vec2 uv, vec2 uv_orig, float rad, float ang)");
    expect(p.comp).toContain("main_shader_sentinel(uv, uv_orig, rad, ang, hue_shader);");
  });

  it("rejects presets that need custom textures", async () => {
    expect(customTextures("sampler2D sampler_worms; sampler sampler_main; sampler_blur1")).toEqual(["worms"]);
    const withTexture = milk().replace("warp_1=`shader_body {", "warp_1=`sampler sampler_clouds; shader_body {");
    await expect(convertMilk(withTexture)).rejects.toThrow(/textures.*clouds/);
  });

  it("rejects shaders that don't parse", async () => {
    await expect(convertMilk(milk().replace("*0.9 +", "*0.9 + +("))).rejects.toBeInstanceOf(PresetUnusableError);
  });
});

describe("passLocals", () => {
  const glsl = "vec4 main_shader_sentinel(vec2 uv) {\n  ret = vec3(rad);\n}\n shader_body {\n  vec4 result = main_shader_sentinel(uv);\n }";
  it("passes MilkDrop's per-pixel inputs into the translated function", () => {
    expect(passLocals(glsl, "warp")).toContain("main_shader_sentinel(uv, uv_orig, rad, ang);");
    expect(passLocals(glsl, "comp")).toContain("vec3 hue_shader) {");
    expect(passLocals("shader_body { ret = 1; }", "warp")).toBe("shader_body { ret = 1; }");
  });
});
