// Gukhanmun: Node.js native addon (napi-rs) TypeScript package for Gukhanmun.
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
 * Node.js native addon (napi-rs) implementation of the Gukhanmun
 * hanja-to-hangul converter.
 *
 * Provides the same `{@link load}` / `{@link Gukhanmun}` contract as
 * `@gukhanmun/wasm` but uses a precompiled native addon for maximum
 * throughput.  Node.js 20+ is required.  The native addon binary
 * (`gukhanmun_napi.node`) must be present in the package directory; build it
 * locally with `mise run napi-build`.
 *
 * The `load()` factory is asynchronous for API uniformity with the WASM
 * backend, but the native addon is synchronously ready—dictionary data is
 * the only async part.
 *
 * @example
 * ```ts
 * import { load } from "@gukhanmun/napi";
 * import { stdictFst } from "@gukhanmun/stdict-fst";
 *
 * const g = await load({ dictionaries: [await stdictFst()] });
 * console.log(g.convert("漢字를 한글로"));  // "한자를 한글로"
 * ```
 *
 * @module @gukhanmun/napi
 */

import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
import { fileURLToPath, pathToFileURL } from "node:url";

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
import { prepareStringFormat, warnLegacyMarkdown } from "../wasm/format.ts";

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

// ── Native addon types ────────────────────────────────────────────────────────

/**
 * Raw compiled-dictionary record passed to the native `NapiGukhanmun.load`
 * factory.
 */
interface RawBinaryDictInput {
  role?: SourceRole;
  format: string;
  bytes: Buffer;
}

/**
 * Raw runtime-dictionary record passed to the native `NapiGukhanmun.load`
 * factory.  The entry list crosses the boundary as JSON so the Rust side can
 * report coded `invalid-input` errors.
 */
interface RawEntryDictInput {
  role?: SourceRole;
  entriesJson: string;
}

/** One element of the ordered dictionary list sent to the native addon. */
type RawDictInput = RawBinaryDictInput | RawEntryDictInput;

interface NativeDictionaryLease {
  id: number;
  lease: unknown;
}

interface NativeLoadedInput {
  loadedId: number;
  // Keep the native lease rooted until Rust has cloned its own reference.
  lease: unknown;
}

/**
 * Opaque stream handle (`External<StreamState>` on the Rust side) returned by
 * `openStream` and passed back to `streamPush` / `streamFinish`.
 */
// deno-lint-ignore no-explicit-any
type NapiStreamHandle = any;

/** Instance methods on the native `NapiGukhanmun` class. */
interface NapiHandle {
  punctuationProfileJson(): string;
  convert(source: string, formatJson: string | null): string;
  openStream(formatJson: string | null): NapiStreamHandle;
  streamPush(stream: NapiStreamHandle, chunk: string): string;
  streamFinish(stream: NapiStreamHandle): string;
}

/** Shape of the napi-rs generated module (`gukhanmun_napi.node`). */
interface NapiAddon {
  NapiGukhanmun: {
    load(
      optionsJson: string | null,
      dicts: (RawDictInput | NativeLoadedInput)[],
    ): NapiHandle;
  };
  loadDictionary(source: RawDictInput): NativeDictionaryLease;
}

// ── Native addon loading ──────────────────────────────────────────────────────

/** Returns the platform-specific optional-dependency package name. */
function detectPlatformPackage(): string {
  const map: Record<string, string> = {
    "darwin-arm64": "aarch64-apple-darwin",
    "darwin-x64": "x86_64-apple-darwin",
    "win32-arm64": "aarch64-pc-windows-msvc",
    "win32-x64": "x86_64-pc-windows-msvc",
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "linux-x64": "x86_64-unknown-linux-gnu",
  };
  const key = `${process.platform}-${process.arch}`;
  const target = map[key];
  if (!target) throw new Error(`No prebuilt @gukhanmun/napi binary for ${key}`);
  return `@gukhanmun/napi-${target}`;
}

/**
 * Loads the native addon at module initialisation time.
 *
 * A locally-built binary (produced by `mise run napi-build`) is tried first so
 * development and CI exercise the freshly compiled addon; a stale platform
 * optional-dependency binary must never shadow it.  A published install ships
 * only `dist/` (see the package `files` field), so no local binary is present
 * there and resolution falls through to the platform-specific optional
 * dependency.
 */
const nativeAddon = (() => {
  const req = createRequire(import.meta.url);
  try {
    return req("./gukhanmun_napi.node") as NapiAddon;
  } catch {
    try {
      return req("../gukhanmun_napi.node") as NapiAddon;
    } catch {
      return req(detectPlatformPackage()) as NapiAddon;
    }
  }
})();

// ── GukhanmunError ────────────────────────────────────────────────────────────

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

// ── Error lifting ─────────────────────────────────────────────────────────────

/**
 * Converts a raw error thrown at the NAPI boundary into a `GukhanmunError`.
 *
 * napi-rs encodes structured errors as JSON in the `message` field:
 * `{"code":"…","message":"…","chain":[…]}`.
 */
function liftNapiError(raw: unknown): GukhanmunError {
  if (raw instanceof GukhanmunError) return raw;
  if (raw instanceof Error) {
    try {
      const parsed = JSON.parse(raw.message) as {
        code?: string;
        message?: string;
        chain?: { code: ErrorCode; message: string }[];
      };
      if (typeof parsed.code === "string") {
        return new GukhanmunError(
          parsed.code as ErrorCode,
          typeof parsed.message === "string" ? parsed.message : raw.message,
          Array.isArray(parsed.chain) ? parsed.chain : [],
        );
      }
    } catch {
      // Not a JSON-encoded napi error; fall through.
    }
  }
  return new GukhanmunError("internal", String(raw));
}

// ── Dictionary loading ────────────────────────────────────────────────────────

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
 * Encodes runtime dictionary entries for the native addon.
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
  let bytes: Buffer;
  if (source.data instanceof ArrayBuffer) {
    bytes = Buffer.from(source.data);
  } else if (ArrayBuffer.isView(source.data)) {
    const view = source.data as ArrayBufferView;
    bytes = Buffer.from(
      view.buffer as ArrayBuffer,
      view.byteOffset,
      view.byteLength,
    );
  } else {
    let url: URL;
    if (source.data instanceof URL) {
      url = source.data;
    } else {
      const str = String(source.data);
      url = str.includes("://") ? new URL(str) : pathToFileURL(str);
    }
    if (url.protocol === "file:") {
      try {
        bytes = await readFile(fileURLToPath(url));
      } catch (e) {
        throw new GukhanmunError(
          "dictionary-load",
          `Failed to read dictionary: ${e instanceof Error ? e.message : String(e)}`,
        );
      }
    } else {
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
      bytes = Buffer.from(await response.arrayBuffer());
    }
  }
  return { format: source.format, bytes, role };
}

const loadedMarker = Symbol.for("gukhanmun.LoadedDictionary");
const loadedDictionaries = new WeakMap<
  LoadedDictionary,
  NativeDictionaryLease
>();

/** Loads one immutable dictionary snapshot for reuse by this backend. */
export async function loadDictionary(
  source: DictionarySource,
): Promise<LoadedDictionary> {
  const raw = await resolveDictionary(source);
  try {
    const lease = nativeAddon.loadDictionary(raw);
    const handle = Object.freeze({
      [loadedMarker]: true,
    }) as unknown as LoadedDictionary;
    loadedDictionaries.set(handle, lease);
    return handle;
  } catch (e) {
    throw liftNapiError(e);
  }
}

// ── Resolved options ──────────────────────────────────────────────────────────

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

// ── Options serialisation ─────────────────────────────────────────────────────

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

// ── GukhanmunImpl ─────────────────────────────────────────────────────────────

function prepareFormatJson(format?: Format): string | null {
  if (format == null) return null;
  if (typeof format === "string") return JSON.stringify(prepareStringFormat(format));
  // Inspect the serialized selector, not the caller's object: getters or
  // toJSON() must run only once, as they did before the warning was added.
  const json = JSON.stringify(format);
  if (json?.startsWith('"')) {
    return JSON.stringify(prepareStringFormat(JSON.parse(json) as string));
  }
  if (json?.startsWith("{")) {
    const { format: name, gfm } = JSON.parse(json) as { format?: unknown; gfm?: unknown };
    if (name === "markdown" && (gfm == null || typeof gfm === "boolean")) {
      warnLegacyMarkdown(gfm ?? undefined);
    }
  }
  return json;
}

/** Internal implementation of the `Gukhanmun` contract backed by the native addon. */
class GukhanmunImpl implements Gukhanmun {
  readonly #handle: NapiHandle;
  readonly options: Readonly<ResolvedOptions>;

  constructor(handle: NapiHandle, resolvedOpts: ResolvedOptions) {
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
      return this.#handle.convert(source, prepareFormatJson(format));
    } catch (e) {
      throw liftNapiError(e);
    }
  }

  /**
   * Returns a `TransformStream` that converts string chunks.
   *
   * Chunks are buffered internally; all output is produced on `flush`.
   * This satisfies batch-equivalence: the output of any chunk partition equals
   * the output of `{@link convert}` on the concatenated input.
   *
   * @param format - Same as {@link convert}.
   * @returns A `TransformStream<string, string>`.
   */
  stream(format?: Format): TransformStream<string, string> {
    const formatJson = prepareFormatJson(format);
    let streamHandle: NapiStreamHandle;
    try {
      streamHandle = this.#handle.openStream(formatJson);
    } catch (e) {
      throw liftNapiError(e);
    }
    const handle = this.#handle;
    return new TransformStream<string, string>({
      transform(chunk, controller): void {
        const out = handle.streamPush(streamHandle, chunk);
        if (out) controller.enqueue(out);
      },
      flush(controller): void {
        try {
          const out = handle.streamFinish(streamHandle);
          if (out) controller.enqueue(out);
        } catch (e) {
          throw liftNapiError(e);
        }
      },
    });
  }
}

// ── load() ───────────────────────────────────────────────────────────────────

/**
 * Creates a Gukhanmun converter with the given options.
 *
 * The native addon is synchronously ready; compiled dictionaries supplied via
 * `{@link GukhanmunOptions.dictionaries}` are fetched or read from disk, while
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
  const resolved = resolveOptions(options);
  const dicts = await Promise.all(
    (options.dictionaries ?? []).map((source) => {
      const loaded = loadedDictionaries.get(source as LoadedDictionary);
      if (loaded !== undefined) {
        return { loadedId: loaded.id, lease: loaded.lease };
      }
      return resolveDictionary(source as DictionarySource);
    }),
  );
  const optionsJson = JSON.stringify(buildRawOptions(options, resolved));
  let handle: NapiHandle;
  try {
    handle = nativeAddon.NapiGukhanmun.load(optionsJson, dicts);
  } catch (e) {
    throw liftNapiError(e);
  }
  const punctuation = JSON.parse(
    handle.punctuationProfileJson(),
  ) as ResolvedPunctuationProfile;
  for (const style of Object.values(punctuation)) {
    if (style != null) Object.freeze(style);
  }
  Object.freeze(punctuation);
  return new GukhanmunImpl(handle, { ...resolved, punctuation });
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
