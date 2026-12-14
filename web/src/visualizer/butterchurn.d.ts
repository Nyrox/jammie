// Minimal types for butterchurn 3 (it ships none). Only what the visualizer uses.
declare module "butterchurn" {
  export interface VisualizerOptions {
    width?: number;
    height?: number;
    pixelRatio?: number;
    textureRatio?: number;
    meshWidth?: number;
    meshHeight?: number;
    /** Compile preset equations with eel-wasm only; never fall back to `new Function`. */
    onlyUseWASM?: boolean;
  }

  export interface ButterchurnVisualizer {
    connectAudio(node: AudioNode): void;
    disconnectAudio(node: AudioNode): void;
    loadPreset(preset: object, blendTime?: number): Promise<void>;
    setRendererSize(width: number, height: number): void;
    render(opts?: { elapsedTime?: number }): void;
    loseGLContext(): void;
    /** Internal, used to detect presets whose shaders fail to compile. */
    gl?: WebGL2RenderingContext;
    renderer?: {
      warpShader?: { shaderProgram?: WebGLProgram };
      compShader?: { shaderProgram?: WebGLProgram };
    };
  }

  const butterchurn: {
    createVisualizer(context: AudioContext, canvas: HTMLCanvasElement, opts?: VisualizerOptions): ButterchurnVisualizer;
  };
  export default butterchurn;
}

// The MilkDrop → Butterchurn conversion helpers (CommonJS bundles without types).
declare module "milkdrop-preset-utils" {
  export interface MilkdropPresetParts {
    presetVersion: number;
    baseVals: Record<string, number>;
    presetInit: string;
    perFrame: string;
    perVertex: string;
    shapes: { baseVals: Record<string, number>; init_eqs_str?: string; frame_eqs_str?: string }[];
    waves: { baseVals: Record<string, number>; init_eqs_str?: string; frame_eqs_str?: string; point_eqs_str?: string }[];
    warp: string;
    comp: string;
  }
  export function splitPreset(text: string): MilkdropPresetParts;
  export function prepareShader(shader: string): string;
  export function processUnOptimizedShader(shader: string): string;
}

declare module "hlslparser-js" {
  /** HLSL → GLSL. Resolves to "parsing failed" (not a rejection) when the source doesn't parse. */
  export function convertHLSLShader(source: string, entryPoint: string, stage: "fs" | "vs"): Promise<string>;
}
