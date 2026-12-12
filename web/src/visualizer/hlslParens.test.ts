// @vitest-environment node
import { describe, expect, it } from "vitest";
import { parenthesizeHlsl as p } from "./hlslParens";

describe("parenthesizeHlsl", () => {
  it("parenthesises operator chains by precedence", () => {
    expect(p("x = a*b + c;")).toBe("x = ((a*b) + c);");
    expect(p("x = a - b + c;")).toBe("x = ((a - b) + c);");
    expect(p("x = a + b*c;")).toBe("x = (a + (b*c));");
    expect(p("x = a*b*c;")).toBe("x = ((a*b)*c);");
    expect(p("if (a*b < c && d > e) ret = 1;")).toBe("if ((((a*b) < c) && (d > e))) ret = 1;");
  });

  it("leaves single operations and non-expressions alone", () => {
    const src = "float3 ret;\nfloat x = a + b;\nreturn float4(ret, 1.0);";
    expect(p(src)).toBe(src);
  });

  it("handles unary operators, calls, members, indexing and casts", () => {
    expect(p("x = -a*b + c;")).toBe("x = ((-a*b) + c);");
    expect(p("x = tex2D(s, uv*2 + 1).xyz*scale1 + bias1;")).toBe("x = ((tex2D(s, ((uv*2) + 1)).xyz*scale1) + bias1);");
    expect(p("x = m[i+1]*2 - 1;")).toBe("x = ((m[i+1]*2) - 1);");
    expect(p("x = (float2)uv*2 + 1;")).toBe("x = (((float2)uv*2) + 1);");
    expect(p("x = a - -b + c;")).toBe("x = ((a - -b) + c);");
  });

  it("treats assignments, commas and ternaries as boundaries", () => {
    expect(p("x += a*b + c;")).toBe("x += ((a*b) + c);");
    expect(p("x = a+b+c > d ? e*f+g : h;")).toBe("x = (((a+b)+c) > d) ? ((e*f)+g) : h;");
    expect(p("f(a*b+c, d-e-f);")).toBe("f(((a*b)+c), ((d-e)-f));");
  });

  it("fixes #define bodies and keeps other directives and comments", () => {
    const src = "#define GetBlur1(uv) (tex2D(sampler_blur1,uv).xyz*scale1 + bias1)\n#ifdef X\n// a*b+c\nx = a*b+c; /* 1+2+3 */";
    expect(p(src)).toBe(
      "#define GetBlur1(uv) (((tex2D(sampler_blur1,uv).xyz*scale1) + bias1))\n#ifdef X\n// a*b+c\nx = ((a*b)+c); /* 1+2+3 */",
    );
  });

  it("recurses into blocks and for loops", () => {
    expect(p("for (int i = 0; i < n*2-1; i++) { s += a*b+c; }")).toBe("for (int i = 0; (i < ((n*2)-1)); i++) { s += ((a*b)+c); }");
  });
});
