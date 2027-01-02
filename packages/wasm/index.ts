// Gukhanmun: WebAssembly implementation of the Gukhanmun hanja-to-hangul converter.
// Copyright (C) 2026–2027  Hong Minhee
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

/**
 * WebAssembly implementation of the Gukhanmun hanja-to-hangul converter.
 *
 * Provides the same `{@link load}` / `{@link Gukhanmun}` contract as
 * `@gukhanmun/napi` but runs in any WebAssembly-capable environment—browsers,
 * Deno 2.0+, Node 20+, and Bun 1.0+.
 *
 * The WASM module is initialised lazily on the first `load()` call and
 * cached for subsequent calls.  Dictionary data (FST format) must be
 * supplied explicitly via `{@link GukhanmunOptions.dictionaries}`.
 *
 * @example
 * ```ts
 * import { load } from "@gukhanmun/wasm";
 * import { stdictFst } from "@gukhanmun/stdict-fst";
 *
 * const g = await load({ dictionaries: [await stdictFst()] });
 * console.log(g.convert("漢字를 한글로"));  // "한자를 한글로"
 * ```
 *
 * @module @gukhanmun/wasm
 */

import type {
  AnnotationGranularity,
  ContextWindow,
  DictionarySource,
  ErrorCode,
  Format,
  Gukhanmun,
  GukhanmunLoadOptions,
  GukhanmunOptions,
  HanjaVariantSet,
  HomophoneDetection,
  LoadedDictionary,
  NumeralStrategy,
  Preset,
  Recovery,
  RenderMode,
  ResolvedPunctuationProfile,
  Segmentation,
  SourcePolicy,
  SourceRole,
} from "@gukhanmun/types";
import { prepareStringFormat, warnLegacyMarkdown } from "./format.ts";

export type {
  AnnotationGranularity,
  ContextWindow,
  CustomPunctuationProfile,
  DelimiterStyle,
  DictionaryEntry,
  DictionarySource,
  Directives,
  ErrorCode,
  FileDictionarySource,
  Format,
  Gukhanmun,
  GukhanmunFactory,
  GukhanmunLoadOptions,
  GukhanmunOptions,
  HanjaVariantSet,
  HomophoneDetection,
  HtmlOptions,
  LoadedDictionary,
  MapDictionarySource,
  MediaType,
  NumeralStrategy,
  OriginalGloss,
  Preset,
  PunctuationPreset,
  Recovery,
  RenderMode,
  ResolvedPunctuationProfile,
  Segmentation,
  SourcePolicy,
  SourceRole,
  SpaceAfter,
  StopStyle,
} from "@gukhanmun/types";

// ── Internal types matching wasm-bindgen exports ─────────────────────────────

/** Low-level handle returned by `new WasmGukhanmun(...)`. */
interface WasmHandleInternal {
  punctuation_profile_json(): string;
  /** One-shot convert. */
  convert(source: string, format: unknown): string;
  /** Opens a streaming handle. */
  open_stream(format: unknown): WasmStreamInternal;
  /** Drops the Rust value. */
  free(): void;
}

/** Low-level streaming handle returned by `open_stream(...)`. */
interface WasmStreamInternal {
  /** Appends a chunk; returns partial output (empty in the current impl). */
  push(chunk: string): string;
  /** Flushes and returns the final output. */
  finish(): string;
  /** Drops the Rust value. */
  free(): void;
}

interface WasmDictionaryInternal {
  free(): void;
}

interface WasmDictionaryInputs {
  insert(index: number, dictionary: WasmDictionaryInternal): void;
  free(): void;
}

/** Shape of the wasm-bindgen generated glue module. */
interface WasmGlue {
  /**
   * Initialises the WASM module.  Accepts the new object form
   * `{ module_or_path }` expected by wasm-bindgen ≥ 0.2.93.
   */
  default(input?: {
    module_or_path: ArrayBuffer | ArrayBufferView | string | URL;
  }): Promise<unknown>;
  /** The exported `WasmGukhanmun` class constructor. */
  WasmGukhanmun: new (
    options: unknown,
    dictionaries: unknown,
    loaded: WasmDictionaryInputs,
  ) => WasmHandleInternal;
  WasmLoadedInputs: new () => WasmDictionaryInputs;
  load_dictionary(source: RawDictInput): WasmDictionaryInternal;
}

// ── Node.js detection ────────────────────────────────────────────────────────

interface NodeFsPromises {
  readFile(
    path: URL,
  ): Promise<{ buffer: ArrayBuffer; byteOffset: number; byteLength: number }>;
}

function isNodeLike(): boolean {
  return (
    typeof (globalThis as { process?: { versions?: { node?: unknown } } })
      .process?.versions?.node === "string"
  );
}

// ── GukhanmunError ───────────────────────────────────────────────────────────

/**
 * Error thrown by `{@link load}`, `{@link Gukhanmun.convert}`, and
 * `{@link Gukhanmun.stream}` when the Rust engine reports a failure.
 *
 * `code` identifies the failure class; `chain` carries the full causal chain
 * materialised at the FFI boundary so callers do not need additional round
 * trips.
 */
export class GukhanmunError extends Error {
  /**
   * Machine-readable error code.
   *
   * @see {@link ErrorCode}
   */
  readonly code: ErrorCode;

  /**
   * Full causal chain from the Rust `Error::source()` traversal, materialised
   * at the FFI boundary.  The first element is the root cause; the last is
   * the immediate error.
   */
  readonly chain: readonly {
    readonly code: ErrorCode;
    readonly message: string;
  }[];

  /**
   * Creates a new `GukhanmunError`.
   *
   * @param code - Machine-readable error code.
   * @param message - Human-readable description.
   * @param chain - Optional causal chain.
   */
  constructor(
    code: ErrorCode,
    message: string,
    chain: readonly { code: ErrorCode; message: string }[] = [],
  ) {
    super(message);
    this.name = "GukhanmunError";
    this.code = code;
    this.chain = chain;
  }
}

// ── WASM initialisation ──────────────────────────────────────────────────────

let wasmInit: Promise<WasmGlue> | undefined;

/**
 * Loads and caches the WASM module.  The module URL is resolved relative to
 * this source file so it works with Deno's module graph and `import.meta.url`.
 *
 * Node.js `fetch()` does not support `file://` URLs, so when the binary is a
 * `file:` URL on Node.js it is read via `node:fs/promises` and passed directly
 * as a `Uint8Array` to the web-target init function, bypassing the
 * streaming-fetch path.  Every other case uses `fetch`: Deno and Bun support
 * `fetch()` for `file://` URLs, and a non-`file:` URL (such as the `https:`
 * URL of a JSR install run on Deno, where `process.versions.node` is also
 * defined) must be fetched since `node:fs` would reject it.
 */
function ensureWasm(): Promise<WasmGlue> {
  if (!wasmInit) {
    const glueHref = new URL("./wasm/web/gukhanmun_wasm.js", import.meta.url)
      .href;
    wasmInit = (async () => {
      // Dynamic import with a runtime URL—not statically analysed so deno
      // check does not fail when the generated glue files are absent at dev
      // time; they are produced by `mise run wasm-build`.
      const mod = (await import(
        /* webpackIgnore: true */ glueHref
      )) as unknown as WasmGlue;
      const wasmUrl = new URL(
        "./wasm/web/gukhanmun_wasm_bg.wasm",
        import.meta.url,
      );
      // Read from disk only when fetch cannot: Node.js with a file: URL.  Any
      // non-file: URL (e.g. an https: JSR install on Deno, where isNodeLike()
      // is also true) must go through fetch, matching resolveDictionary below.
      if (isNodeLike() && wasmUrl.protocol === "file:") {
        // Non-literal specifier prevents deno check from statically resolving
        // node:fs/promises types, which would require @types/node.
        const specifier: string = "node:fs/promises";
        const fs = (await import(
          /* webpackIgnore: true */ specifier
        )) as unknown as NodeFsPromises;
        const buf = await fs.readFile(wasmUrl);
        const bytes = new Uint8Array(
          buf.buffer,
          buf.byteOffset,
          buf.byteLength,
        );
        await mod.default({ module_or_path: bytes });
      } else {
        // Fetch the binary explicitly rather than letting the glue resolve it
        // relative to its own URL.  Bundlers (Rspack/webpack/Vite) emit the
        // file referenced by `new URL(..., import.meta.url)` above as a hashed
        // asset and rewrite `wasmUrl` to match, so passing the bytes here keeps
        // the glue from looking up the original unhashed filename and 404ing.
        const response = await fetch(wasmUrl);
        if (!response.ok) {
          throw new Error(
            `Failed to fetch WASM binary: HTTP ${response.status}`,
          );
        }
        const bytes = new Uint8Array(await response.arrayBuffer());
        await mod.default({ module_or_path: bytes });
      }
      return mod;
    })();
  }
  return wasmInit;
}

// ── Dictionary loading ───────────────────────────────────────────────────────

/** A compiled-dictionary record passed to the WASM constructor. */
interface RawBinaryDictInput {
  role?: SourceRole;
  format: string;
  bytes: Uint8Array;
}

/**
 * A runtime-dictionary record passed to the WASM constructor.  The entry list
 * crosses the boundary as JSON so the Rust side can report coded
 * `invalid-input` errors.
 */
interface RawEntryDictInput {
  role?: SourceRole;
  entriesJson: string;
}

/** One element of the ordered dictionary list sent to the WASM constructor. */
type RawDictInput = RawBinaryDictInput | RawEntryDictInput;

const loadedMarker = Symbol.for("gukhanmun.LoadedDictionary");
const loadedDictionaries = new WeakMap<
  LoadedDictionary,
  WasmDictionaryInternal
>();

/** Rejects a source that is not an object before any property is read. */
function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

/** The entry fields {@link DictionaryEntry} declares, in serialisation order. */
const DICTIONARY_ENTRY_FIELDS = [
  "hanja",
  "reading",
  "suffixReading",
  "preference",
  "requireHanja",
  "requireHangul",
] as const;

/**
 * Encodes runtime dictionary entries for the WASM boundary.
 *
 * Each entry is copied field by field, so a class instance exposing its
 * properties through getters serialises the same values it presents, and any
 * extra property a caller carries is dropped rather than rejected.  The copy
 * also keeps `NaN` and `±Infinity` preferences visible: `JSON.stringify` would
 * erase them to `null`, which the Rust side reads as "absent".
 */
function encodeEntries(entries: unknown): string {
  if (!Array.isArray(entries)) {
    throw new GukhanmunError(
      "invalid-input",
      "Dictionary 'entries' must be an array",
    );
  }
  const records: unknown[] = [];
  for (const [index, entry] of (entries as readonly unknown[]).entries()) {
    if (!isRecord(entry)) {
      // Let the Rust side report the shape of a non-object element.
      records.push(entry);
      continue;
    }
    const record: Record<string, unknown> = {};
    for (const field of DICTIONARY_ENTRY_FIELDS) record[field] = entry[field];
    const preference = record["preference"];
    if (preference != null && !Number.isInteger(preference)) {
      throw new GukhanmunError(
        "invalid-input",
        `dictionary entry ${index} has a non-integer \`preference\`: ${String(preference)}`,
      );
    }
    records.push(record);
  }
  try {
    return JSON.stringify(records);
  } catch (e) {
    throw new GukhanmunError(
      "invalid-input",
      `Dictionary entries are not serialisable: ${e instanceof Error ? e.message : String(e)}`,
    );
  }
}

async function resolveDictionary(
  source: DictionarySource,
): Promise<RawDictInput> {
  if (typeof source !== "object" || source === null) {
    throw new GukhanmunError(
      "invalid-input",
      "Each dictionary must be an object",
    );
  }
  const role = source.role;
  if (
    role !== undefined && role !== "override" && role !== "reference" &&
    role !== "loanword"
  ) {
    throw new GukhanmunError(
      "invalid-input",
      `Unknown dictionary source role: ${String(role)}`,
    );
  }
  if ("entries" in source) {
    if ("format" in source || "data" in source) {
      throw new GukhanmunError(
        "invalid-input",
        "A dictionary must not combine 'entries' with 'format' or 'data'",
      );
    }
    return { entriesJson: encodeEntries(source.entries), role };
  }
  if (source.data === undefined && Object.hasOwn(source, loadedMarker)) {
    throw new GukhanmunError(
      "invalid-input",
      "Expected a local dictionary source",
    );
  }
  if (source.data instanceof ArrayBuffer) {
    return { format: source.format, role, bytes: new Uint8Array(source.data) };
  }
  if (ArrayBuffer.isView(source.data)) {
    const view = source.data as ArrayBufferView;
    return {
      format: source.format,
      role,
      bytes: new Uint8Array(view.buffer, view.byteOffset, view.byteLength),
    };
  }
  let url: URL;
  if (source.data instanceof URL) {
    url = source.data;
  } else {
    const str = String(source.data);
    if (str.includes("://")) {
      url = new URL(str);
    } else if (isNodeLike()) {
      const specifier: string = "node:url";
      const nodeUrl = (await import(
        /* webpackIgnore: true */ specifier
      )) as unknown as {
        pathToFileURL(path: string): URL;
      };
      url = nodeUrl.pathToFileURL(str);
    } else {
      throw new GukhanmunError(
        "invalid-input",
        "File path strings require a Node.js environment; use URL or ArrayBuffer in browsers",
      );
    }
  }
  if (isNodeLike() && url.protocol === "file:") {
    const specifier: string = "node:fs/promises";
    const fs = (await import(
      /* webpackIgnore: true */ specifier
    )) as unknown as NodeFsPromises;
    let buf: { buffer: ArrayBuffer; byteOffset: number; byteLength: number };
    try {
      buf = await fs.readFile(url);
    } catch (e) {
      throw new GukhanmunError(
        "dictionary-load",
        `Failed to read dictionary: ${e instanceof Error ? e.message : String(e)}`,
      );
    }
    return {
      format: source.format,
      role,
      bytes: new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength),
    };
  }
  let response: Response;
  try {
    response = await fetch(url);
  } catch (e) {
    throw new GukhanmunError(
      "dictionary-load",
      `Failed to fetch dictionary: ${e instanceof Error ? e.message : String(e)}`,
    );
  }
  if (!response.ok) {
    throw new GukhanmunError(
      "dictionary-load",
      `Failed to fetch dictionary: HTTP ${response.status}`,
    );
  }
  return {
    format: source.format,
    role,
    bytes: new Uint8Array(await response.arrayBuffer()),
  };
}

// ── GukhanmunImpl ────────────────────────────────────────────────────────────

/** Resolved default options stored on the `Gukhanmun` instance. */
interface ResolvedOptions {
  readonly punctuation: ResolvedPunctuationProfile;
  readonly preset: Preset;
  readonly rendering: RenderMode;
  readonly hanjaVariantSet: HanjaVariantSet;
  readonly annotationGranularity: AnnotationGranularity;
  readonly ignoreDictionaryRequiredHanja: boolean;
  readonly segmentation: Segmentation;
  readonly sourcePolicy: SourcePolicy;
  readonly referenceOnly: boolean;
  readonly numerals: NumeralStrategy;
  readonly initialSoundLaw: boolean;
  readonly homophoneWindow: ContextWindow;
  readonly homophoneDetection: HomophoneDetection;
  readonly firstOccurrenceWindow: ContextWindow;
  readonly collapseRedundantParens: boolean;
  readonly recovery: Recovery;
}

function prepareFormat(format?: Format): unknown {
  if (format == null) return null;
  if (typeof format === "string") return prepareStringFormat(format);
  // Match the binding's Reflect.get() semantics. Pass it a snapshot so it
  // doesn't read the caller's legacy properties a second time.
  let gfm: unknown;
  try {
    if (Reflect.get(format, "format") !== "markdown") return {};
    try {
      gfm = Reflect.get(format, "gfm");
    } catch {
      // The binding treats a failed read of gfm as false.
    }
  } catch {
    return {};
  }
  warnLegacyMarkdown(typeof gfm === "boolean" ? gfm : undefined);
  return { format: "markdown", gfm: gfm === true };
}

/** Internal implementation of the `Gukhanmun` contract. */
class GukhanmunImpl implements Gukhanmun {
  readonly #handle: WasmHandleInternal;
  readonly options: Readonly<ResolvedOptions>;

  constructor(handle: WasmHandleInternal, resolvedOpts: ResolvedOptions) {
    this.#handle = handle;
    this.options = resolvedOpts;
  }

  /**
   * Converts `source` in one shot.
   *
   * @param source - Input string.
   * @param format - Input/output media type. Defaults to `"text/plain"`.
   * @returns Converted string.
   * @throws {@link GukhanmunError} on conversion failure.
   */
  convert(source: string, format?: Format): string {
    try {
      return this.#handle.convert(source, prepareFormat(format));
    } catch (e) {
      throw liftError(e);
    }
  }

  /**
   * Returns a `TransformStream` that converts string chunks.
   *
   * Chunks are buffered internally and the full conversion runs on `flush`.
   * This satisfies batch-equivalence: the output of any chunk partition equals
   * the output of `{@link convert}` on the concatenated input.
   *
   * @param format - Same as {@link convert}.
   * @returns A `TransformStream<string, string>`.
   */
  stream(format?: Format): TransformStream<string, string> {
    let streamHandle: WasmStreamInternal;
    try {
      streamHandle = this.#handle.open_stream(prepareFormat(format));
    } catch (e) {
      throw liftError(e);
    }
    return new TransformStream<string, string>({
      transform(chunk, controller): void {
        const out = streamHandle.push(chunk);
        if (out) controller.enqueue(out);
      },
      flush(controller): void {
        try {
          const out = streamHandle.finish();
          if (out) controller.enqueue(out);
        } catch (e) {
          throw liftError(e);
        } finally {
          streamHandle.free();
        }
      },
    });
  }
}

// ── Error lifting ────────────────────────────────────────────────────────────

/** Converts a raw error object thrown from the WASM boundary into a `GukhanmunError`. */
function liftError(raw: unknown): GukhanmunError {
  if (raw instanceof GukhanmunError) return raw;
  if (raw != null && typeof raw === "object") {
    const obj = raw as Record<string, unknown>;
    const code = (
      typeof obj["code"] === "string" ? obj["code"] : "internal"
    ) as ErrorCode;
    const message = typeof obj["message"] === "string" ? obj["message"] : String(raw);
    const chain = Array.isArray(obj["chain"])
      ? (obj["chain"] as { code: ErrorCode; message: string }[])
      : [];
    return new GukhanmunError(code, message, chain);
  }
  return new GukhanmunError("internal", String(raw));
}

// ── Resolved options helpers ─────────────────────────────────────────────────

function resolveOptions(opts: GukhanmunLoadOptions = {}): ResolvedOptions {
  const preset = opts.preset ?? "ko-kr";
  const koKp = preset === "ko-kp";
  return {
    punctuation: { comma: null, period: null, single: null, double: null },
    preset,
    rendering: opts.rendering ?? "hangul-only",
    hanjaVariantSet: opts.hanjaVariantSet ?? "as-dictionary",
    annotationGranularity: opts.annotationGranularity ?? "word",
    ignoreDictionaryRequiredHanja: opts.ignoreDictionaryRequiredHanja ?? false,
    segmentation: opts.segmentation ?? "lattice",
    sourcePolicy: opts.sourcePolicy ?? "reference-authorized",
    referenceOnly: opts.referenceOnly ?? false,
    numerals: opts.numerals ?? "hangul-phonetic",
    initialSoundLaw: opts.initialSoundLaw ?? (koKp ? false : true),
    homophoneWindow: opts.homophoneWindow ?? (koKp ? "off" : "per-block"),
    homophoneDetection: opts.homophoneDetection ?? "context-local",
    firstOccurrenceWindow: opts.firstOccurrenceWindow ?? "off",
    collapseRedundantParens: opts.collapseRedundantParens ?? true,
    recovery: opts.recovery ?? "strict",
  };
}

// ── load() ───────────────────────────────────────────────────────────────────

/**
 * Creates a Gukhanmun converter with the given options.
 *
 * Initialises the WASM module on the first call (subsequent calls reuse the
 * cached module).  Compiled dictionaries supplied via
 * `{@link GukhanmunOptions.dictionaries}` are fetched, while
 * `{@link MapDictionarySource}` entry lists are serialised and built in memory
 * as Rust `MapDictionary` values.
 *
 * Note: unlike the Rust `ko-kr` preset, the JavaScript preset never includes a
 * bundled dictionary.  Pass `dictionaries: [await stdictFst()]` to include the
 * Standard Korean Language Dictionary.
 *
 * @param options - Conversion options.  All fields are optional; defaults match
 *   the `ko-kr` preset.
 * @returns A `{@link Gukhanmun}` instance.
 * @throws {@link GukhanmunError} on invalid options or dictionary load failure.
 */
export async function load(
  options: GukhanmunLoadOptions = {},
): Promise<Gukhanmun> {
  const wasm = await ensureWasm();
  const resolved = resolveOptions(options);

  const loaded: [number, WasmDictionaryInternal][] = [];
  const dicts = await Promise.all(
    (options.dictionaries ?? []).map((source, i) => {
      const native = loadedDictionaries.get(source as LoadedDictionary);
      if (native !== undefined) {
        loaded.push([i, native]);
        return null;
      }
      return resolveDictionary(source as DictionarySource);
    }),
  );

  const rawOpts = buildRawOptions(options, resolved);

  let handle: WasmHandleInternal;
  const inputs = new wasm.WasmLoadedInputs();
  try {
    for (const [index, native] of loaded) inputs.insert(index, native);
    handle = new wasm.WasmGukhanmun(rawOpts, dicts, inputs);
  } catch (e) {
    throw liftError(e);
  } finally {
    inputs.free();
  }

  const punctuation = JSON.parse(
    handle.punctuation_profile_json(),
  ) as ResolvedPunctuationProfile;
  for (const style of Object.values(punctuation)) {
    if (style != null) Object.freeze(style);
  }
  Object.freeze(punctuation);
  return new GukhanmunImpl(handle, { ...resolved, punctuation });
}

/** Loads one immutable dictionary snapshot for reuse by this backend. */
export async function loadDictionary(
  source: DictionarySource,
): Promise<LoadedDictionary> {
  const wasm = await ensureWasm();
  const raw = await resolveDictionary(source);
  try {
    const native = wasm.load_dictionary(raw);
    const handle = Object.freeze({
      [loadedMarker]: true,
    }) as unknown as LoadedDictionary;
    loadedDictionaries.set(handle, native);
    return handle;
  } catch (e) {
    throw liftError(e);
  }
}

// ── Options serialisation ────────────────────────────────────────────────────

/** Builds the plain-object options passed across the WASM boundary. */
function buildRawOptions(
  opts: GukhanmunLoadOptions,
  resolved: ResolvedOptions,
): Record<string, unknown> {
  const raw: Record<string, unknown> = {
    punctuationJson: punctuationJson(opts.punctuation),
    preset: resolved.preset,
    rendering: resolved.rendering,
    hanjaVariantSet: resolved.hanjaVariantSet,
    annotationGranularity: resolved.annotationGranularity,
    ignoreDictionaryRequiredHanja: resolved.ignoreDictionaryRequiredHanja,
    segmentation: resolved.segmentation,
    sourcePolicy: resolved.sourcePolicy,
    referenceOnly: resolved.referenceOnly,
    numerals: resolved.numerals,
    initialSoundLaw: resolved.initialSoundLaw,
    homophoneWindow: resolved.homophoneWindow,
    homophoneDetection: resolved.homophoneDetection,
    firstOccurrenceWindow: resolved.firstOccurrenceWindow,
    collapseRedundantParens: resolved.collapseRedundantParens,
    recovery: resolved.recovery,
  };
  if (resolved.rendering === "original" && opts.originalGloss != null) {
    raw["originalGloss"] = opts.originalGloss;
  }
  if (opts.directives != null) {
    raw["directives"] = {
      requireHanja: opts.directives.requireHanja ?? [],
      requireHangul: opts.directives.requireHangul ?? [],
      skipAnnotation: opts.directives.skipAnnotation ?? [],
    };
  }
  if (opts.html != null) {
    raw["html"] = {
      preserveClasses: opts.html.preserveClasses ?? [],
      preserveAttributes: opts.html.preserveAttributes ?? [],
    };
  }
  return raw;
}

/** Reject ill-formed UTF-16 before a native boundary could replace surrogates. */
function punctuationJson(value: GukhanmunOptions["punctuation"]): string {
  try {
    return JSON.stringify(
      value === undefined ? "preserve" : value,
      (_key, v: unknown) => {
        if (
          typeof v === "string" && Array.from(v).some((c) => {
            const code = c.codePointAt(0)!;
            return code >= 0xd800 && code <= 0xdfff;
          })
        ) throw new Error("Punctuation strings must contain Unicode scalars");
        return v;
      },
    );
  } catch (error) {
    throw new GukhanmunError(
      "invalid-input",
      error instanceof Error ? error.message : String(error),
    );
  }
}
