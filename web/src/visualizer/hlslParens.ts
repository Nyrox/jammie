// Works around a bug in hlslparser-js (the HLSL→GLSL translator used for MilkDrop shaders): in a
// chain of binary operators such as `a*b + c` or `a - b + c`, it drops every operator whose left
// operand is itself an unparenthesised binary expression and emits `bool(…) && bool(…)` instead.
// Fully parenthesising binary expressions (`((a*b) + c)`) sidesteps it, so we do that to the HLSL
// source before translating. The rewrite only adds parentheses that follow C/HLSL precedence, so
// it doesn't change what the shader computes.

const PRECEDENCE: Record<string, number> = {
  "*": 10, "/": 10, "%": 10,
  "+": 9, "-": 9,
  "<<": 8, ">>": 8,
  "<": 7, ">": 7, "<=": 7, ">=": 7,
  "==": 6, "!=": 6,
  "&": 5, "^": 4, "|": 3,
  "&&": 2, "||": 1,
};
const UNARY = new Set(["-", "+", "!", "~", "++", "--"]);
const OPEN: Record<string, string> = { "(": ")", "[": "]", "{": "}" };
const CAST_TYPE = /^(?:float|half|double|int|uint|bool|min16float|min10float)(?:[1-4](?:x[1-4])?)?$/;
const TOKEN =
  /\s+|\/\/[^\n]*|\/\*[\s\S]*?\*\/|[A-Za-z_]\w*|(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?[fFhHlLuU]?|<<=|>>=|\+\+|--|<<|>>|<=|>=|==|!=|&&|\|\||[-+*/%&|^]=|[^\s]/g;

interface Token {
  /** Whitespace and comments before the token. */
  ws: string;
  text: string;
  /** Parentheses to insert before / after it. */
  open: number;
  close: number;
}

/** Tokens with the whitespace/comments preceding each one. */
function tokenize(src: string): { tokens: Token[]; tail: string } {
  const out: Token[] = [];
  let ws = "";
  for (const m of src.matchAll(TOKEN)) {
    const t = m[0];
    if (/^\s/.test(t) || t.startsWith("//") || t.startsWith("/*")) ws += t;
    else {
      out.push({ ws, text: t, open: 0, close: 0 });
      ws = "";
    }
  }
  return { tokens: out, tail: ws };
}

const isIdent = (t: string) => /^[A-Za-z_]/.test(t);
const isNumber = (t: string) => /^(?:\d|\.\d)/.test(t);

/**
 * Marks parentheses for the tokens in [start, end) (one nesting level; groups are recursed into).
 * Returns nothing; positions are recorded on the tokens' open/close counters.
 */
function fixRange(tokens: Token[], start: number, end: number): void {
  // Index of the matching closer for each opener in range.
  const match = new Map<number, number>();
  const stack: number[] = [];
  for (let i = start; i < end; i++) {
    const t = tokens[i].text;
    if (OPEN[t]) stack.push(i);
    else if (t === ")" || t === "]" || t === "}") {
      const o = stack.pop();
      if (o !== undefined && OPEN[tokens[o].text] === t) match.set(o, i);
    }
  }

  let i = start;
  /** Parse one operand unit starting at i; returns the index after it, or -1 if none. */
  const unit = (j: number): number => {
    // Prefix operators and C-style casts.
    while (j < end) {
      const t = tokens[j].text;
      if (UNARY.has(t)) j++;
      else if (t === "(" && match.has(j) && match.get(j) === j + 2 && CAST_TYPE.test(tokens[j + 1].text) && j + 3 < end && startsOperand(j + 3)) j += 3;
      else break;
    }
    if (j >= end) return -1;
    const t = tokens[j].text;
    if (OPEN[t]) {
      if (!match.has(j)) return -1;
      fixRange(tokens, j + 1, match.get(j)!);
      j = match.get(j)! + 1;
    } else if (isIdent(t) || isNumber(t)) j++;
    else return -1;
    // Postfix: calls, indexing, member access, ++/--.
    while (j < end) {
      const p = tokens[j].text;
      if ((p === "(" || p === "[") && match.has(j)) {
        fixRange(tokens, j + 1, match.get(j)!);
        j = match.get(j)! + 1;
      } else if (p === "." && j + 1 < end && isIdent(tokens[j + 1].text)) j += 2;
      else if (p === "++" || p === "--") j++;
      else break;
    }
    return j;
  };
  const startsOperand = (j: number): boolean => {
    const t = tokens[j]?.text;
    return !!t && (isIdent(t) || isNumber(t) || t === "(" || UNARY.has(t));
  };

  while (i < end) {
    const first = unit(i);
    if (first < 0) {
      // Not an operand (separator such as ; , = ? :, or a stray token): skip it.
      if (OPEN[tokens[i].text] && match.has(i)) {
        fixRange(tokens, i + 1, match.get(i)!);
        i = match.get(i)! + 1;
      } else i++;
      continue;
    }
    // A chain: unit (binop unit)*
    const units: [number, number][] = [[i, first - 1]];
    const ops: string[] = [];
    let j = first;
    while (j < end && PRECEDENCE[tokens[j].text] !== undefined) {
      const next = unit(j + 1);
      if (next < 0) break;
      ops.push(tokens[j].text);
      units.push([j + 1, next - 1]);
      j = next;
    }
    if (ops.length >= 2) markChain(tokens, units, ops);
    i = j;
  }
}

/** Precedence climbing over a chain; every binary node gets explicit parentheses. */
function markChain(tokens: Token[], units: [number, number][], ops: string[]): void {
  let k = 0;
  const parse = (minPrec: number): [number, number] => {
    let left = units[k];
    while (k < ops.length && PRECEDENCE[ops[k]] >= minPrec) {
      const prec = PRECEDENCE[ops[k]];
      k++;
      const right = parse(prec + 1);
      left = [left[0], right[1]];
      tokens[left[0]].open++;
      tokens[left[1]].close++;
    }
    return left;
  };
  // The outermost node needs no parentheses of its own, but they're harmless; keep it simple.
  parse(0);
}

export function parenthesizeHlsl(src: string): string {
  const out: string[] = [];
  let code: string[] = [];
  const flush = () => {
    if (code.length) out.push(fixSnippet(code.join("\n")));
    code = [];
  };
  for (const line of src.split("\n")) {
    if (!/^\s*#/.test(line)) {
      code.push(line);
      continue;
    }
    // Preprocessor lines: keep the directive; a #define's body is fixed as its own snippet.
    flush();
    const m = /^(\s*#\s*define\s+\w+(?:\([^)]*\))?\s)(.*)$/.exec(line);
    out.push(m ? m[1] + fixSnippet(m[2]) : line);
  }
  flush();
  return out.join("\n");
}

function fixSnippet(src: string): string {
  const { tokens, tail } = tokenize(src);
  fixRange(tokens, 0, tokens.length);
  return tokens.map((t) => t.ws + "(".repeat(t.open) + t.text + ")".repeat(t.close)).join("") + tail;
}
