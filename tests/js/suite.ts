// Gukhanmun: Shared, binding-agnostic integration suite run against every JS binding.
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

// The suite is written once here and registered against each binding
// (`@gukhanmun/wasm`, `@gukhanmun/napi`) by a thin `*.test.ts` entry point that
// injects that binding's `load` / `GukhanmunError`.  It uses only `node:test`
// and `node:assert/strict`, which Node.js, Deno, and Bun all implement, so the
// same cases run unchanged on all three runtimes.

import { describe, test } from "node:test";
import assert from "node:assert/strict";
import { configure, type LogRecord, reset } from "@logtape/logtape";
import { stdictFst } from "../../packages/stdict-fst/index.ts";
import { opendictGeneralFst, opendictNorthKoreanFst } from "../../packages/opendict-fst/index.ts";
import { opendictGeneralCdb, opendictNorthKoreanCdb } from "../../packages/opendict-cdb/index.ts";
import { stdictCdb } from "../../packages/stdict-cdb/index.ts";
import type {
  DictionarySource,
  FileDictionarySource,
  Format,
  Gukhanmun,
  GukhanmunFactory,
  GukhanmunLoadOptions,
  GukhanmunOptions,
  LoadedDictionary,
  MediaType,
} from "../../packages/types/index.ts";

// ── Injected binding ─────────────────────────────────────────────────────────

/** The two values each binding package exports that the suite exercises. */
export interface Binding {
  /** The package's `load` factory. */
  load: (options?: GukhanmunLoadOptions) => Promise<Gukhanmun>;
  loadDictionary: (source: DictionarySource) => Promise<LoadedDictionary>;
  foreignLoad?: (source: DictionarySource) => Promise<LoadedDictionary>;
  /**
   * The package's `GukhanmunError` class.  Typed as a loose error constructor
   * so both bindings' concrete classes (whose constructors take
   * `(code, message, chain?)`) are assignable here; the suite only uses it for
   * `instanceof` checks, never to construct.
   */
  // deno-lint-ignore no-explicit-any
  GukhanmunError: new (...args: any[]) => Error & { readonly code: string };
}

// ── Helpers ──────────────────────────────────────────────────────────────────

async function readFixture(relPath: string): Promise<string> {
  const url = new URL(`../fixtures/${relPath}`, import.meta.url);
  // Non-literal specifier keeps `deno check` from statically resolving
  // node:fs/promises types (which would require @types/node).
  const specifier: string = "node:fs/promises";
  type Fs = { readFile(path: URL, encoding: string): Promise<string> };
  const { readFile } = (await import(specifier)) as unknown as Fs;
  return readFile(url, "utf8");
}

async function streamAll(
  stream: TransformStream<string, string>,
  chunks: readonly string[],
): Promise<string> {
  const parts: string[] = [];
  // Read concurrently with writing to avoid backpressure deadlock: writer.close()
  // may not resolve until the reader has drained the readable side.
  const readDone = (async () => {
    const reader = stream.readable.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value) parts.push(value);
    }
  })();
  const writer = stream.writable.getWriter();
  for (const chunk of chunks) await writer.write(chunk);
  await writer.close();
  await readDone;
  return parts.join("");
}

/**
 * The bundled Standard Korean Language Dictionary in each available backend
 * format.  `packages/stdict-{fst,cdb}/` are built from the same
 * `gukhanmun-stdict` data, so both must yield identical conversions.
 */
const dictionaryBackends: readonly (readonly [
  string,
  () => Promise<FileDictionarySource>,
])[] = [
  ["fst", stdictFst],
  ["cdb", stdictCdb],
];

// ── Suite ────────────────────────────────────────────────────────────────────

/**
 * Registers the full integration suite against one binding.
 *
 * Call once per binding from a `node --test` / `deno test` / `bun test` entry
 * file.  `name` only labels the test output (e.g. `"wasm"`, `"napi"`).
 */
export function registerSuite(name: string, binding: Binding): void {
  const { load, loadDictionary, foreignLoad, GukhanmunError } = binding;

  describe(`${name}: media types`, () => {
    const source = "| 漢字 | 學校 |\n| --- | --- |\n| 漢字 | 學校 |\n";
    const cases = [
      ["text/plain", "text", "<code>漢字</code>"],
      ["text/html", "html", "<code>漢字</code>"],
      ["text/markdown", "markdown", source],
      ["text/markdown", { format: "markdown" }, source],
      ["text/markdown", { format: "markdown", gfm: false }, source],
      ["text/markdown; variant=GFM", { format: "markdown", gfm: true }, source],
    ] as const satisfies readonly (readonly [MediaType, Format, string])[];

    test("convert and stream match their legacy equivalents", async () => {
      const g = await load();
      for (const [mediaType, legacy, input] of cases) {
        const converted = g.convert(input, mediaType);
        assert.equal(converted, g.convert(input, legacy));
        assert.equal(await streamAll(g.stream(mediaType), [...input]), converted);
        assert.equal(await streamAll(g.stream(legacy), [...input]), converted);
      }
      const plain = g.convert("<code>漢字</code>", "text/plain");
      assert.equal(g.convert("<code>漢字</code>"), plain);
      assert.equal(await streamAll(g.stream(), ["<code>", "漢字</code>"]), plain);
      assert.notEqual(plain, g.convert("<code>漢字</code>", "text/html"));
      assert.notEqual(
        g.convert(source, "text/markdown; variant=GFM"),
        g.convert(source, "text/markdown"),
      );
    });

    test("runtime parses variants like the CLI", async () => {
      // Widened MIME strings are accepted by the runtime, not the declaration.
      const g = await load();
      const inputs = [
        ["text/markdown;variant=GFM", "text/markdown; variant=GFM", source],
        ['  text/markdown ; foo=bar; VARIANT = "gfm"  ', "text/markdown; variant=GFM", source],
        ["text/markdown;variant=CommonMark;variant=GFM", "text/markdown", source],
        ["text/plain; charset=UTF-8", "text/plain", "<code>漢字</code>"],
        ["text/html; charset=UTF-8", "text/html", "<code>漢字</code>"],
      ] as const;
      for (const [raw, canonical, input] of inputs) {
        const expected = g.convert(input, canonical);
        // @ts-expect-error Only canonical spellings are in the public type.
        assert.equal(g.convert(input, raw), expected);
        // @ts-expect-error Only canonical spellings are in the public type.
        assert.equal(await streamAll(g.stream(raw), [...input]), expected);
      }
    });

    test("unsupported media types and variants retain the error code", async () => {
      const g = await load();
      const unsupported = (error: unknown) =>
        error instanceof GukhanmunError && error.code === "unsupported-content-type";
      for (const format of ["application/json", "text/markdown; variant=unknown"]) {
        // @ts-expect-error Unsupported media types cannot be passed in TypeScript.
        assert.throws(() => g.convert(source, format), unsupported);
        // @ts-expect-error Unsupported media types cannot be passed in TypeScript.
        assert.throws(() => g.stream(format), unsupported);
      }
    });

    test("only legacy selectors warn", async () => {
      const g = await load();
      const records: LogRecord[] = [];
      await configure({
        sinks: {
          capture: (record) => {
            records.push(record);
          },
        },
        loggers: [
          { category: ["gukhanmun"], lowestLevel: "warning", sinks: ["capture"] },
          { category: ["logtape", "meta"], sinks: [] },
        ],
      });
      try {
        g.convert(source);
        await streamAll(g.stream(), [source]);
        // @ts-expect-error This alternate spelling is only accepted at runtime.
        g.convert(source, "text/markdown;variant=GFM");
        // @ts-expect-error This alternate spelling is only accepted at runtime.
        await streamAll(g.stream("text/markdown;variant=GFM"), [source]);
        for (const [mediaType, legacy, input] of cases) {
          g.convert(input, mediaType);
          await streamAll(g.stream(mediaType), [input]);
          assert.equal(records.length, 0);

          g.convert(input, legacy);
          const stream = g.stream(legacy);
          assert.equal(records.length, 2);
          await streamAll(stream, Array.from(input));

          const warnings = records.splice(0);
          assert.equal(warnings.length, 2);
          for (const record of warnings) {
            assert.deepEqual(record.category, ["gukhanmun", "format"]);
            assert.equal(record.level, "warning");
            assert.equal(record.properties.kind, "deprecation");
            assert.equal(record.properties.replacement, mediaType);
            assert.equal(typeof record.properties.format, "string");
            assert.match(String(record.rawMessage), /removed in Gukhanmun 1\.0/);
          }
        }

        const legacyNull = { format: "markdown" as const, gfm: null };
        // @ts-expect-error The legacy runtime accepts null as omitted.
        assert.equal(g.convert(source, legacyNull), g.convert(source, "text/markdown"));
        // @ts-expect-error The legacy runtime accepts null as omitted.
        const stream = g.stream(legacyNull);
        assert.equal(await streamAll(stream, [source]), g.convert(source, "text/markdown"));
        assert.deepEqual(
          records.splice(0).map((record) => record.properties.replacement),
          ["text/markdown", "text/markdown"],
        );

        let reads = 0;
        const legacy = {
          format: "markdown" as const,
          get gfm() {
            return ++reads % 2 !== 0;
          },
        };
        assert.equal(g.convert(source, legacy), g.convert(source, "text/markdown; variant=GFM"));
        assert.equal(
          await streamAll(g.stream(legacy), [source]),
          g.convert(source, "text/markdown"),
        );
        assert.equal(reads, 2);
        assert.deepEqual(
          records.splice(0).map((record) => record.properties.replacement),
          ["text/markdown; variant=GFM", "text/markdown"],
        );

        // Node-API has always accepted selectors that serialize to a string.
        if (name === "napi") {
          const input = "<code>漢字</code>";
          const expected = g.convert(input, "text/html");
          let calls = 0;
          const serialized = {
            toJSON() {
              return ++calls === 1 ? "html" : "text/html; charset=UTF-8";
            },
          };
          // @ts-expect-error Only strings and legacy Markdown objects are declared.
          assert.equal(g.convert(input, serialized), expected);
          // @ts-expect-error Only strings and legacy Markdown objects are declared.
          const stream = g.stream(serialized);
          assert.equal(await streamAll(stream, [input]), expected);
          assert.equal(calls, 2);
          assert.deepEqual(records.map((record) => record.properties.replacement), ["text/html"]);
        }
      } finally {
        await reset();
      }
    });
  });

  describe(`${name}: reusable dictionaries`, () => {
    for (const [format, getSource] of dictionaryBackends) {
      test(`${format}: retained converters keep independent settings`, async () => {
        const options = { homophoneWindow: "off" } as const;
        const makeConverters = async () => {
          const reference = await loadDictionary(await getSource());
          assert(Object.isFrozen(reference));
          const plain = await load({
            ...options,
            dictionaries: [
              reference,
              { entries: [{ hanja: "東京", reading: "도쿄" }] },
              reference,
            ],
          });
          const ruby = await load({
            ...options,
            rendering: "ruby-on-hangul",
            dictionaries: [
              { entries: [{ hanja: "東京", reading: "동경" }] },
              reference,
            ],
          });
          return { plain, ruby };
        };
        const { plain, ruby } = await makeConverters();
        const legacyFactory: GukhanmunFactory = { load };
        const legacyOptions: GukhanmunOptions = options;
        const rawSources: readonly DictionarySource[] = legacyOptions.dictionaries ?? [];
        const withoutReference = await legacyFactory.load({
          ...legacyOptions,
          dictionaries: rawSources,
        });
        assert.notEqual(withoutReference.convert("無條件降服"), "무조건항복");
        assert.equal(plain.convert("東京"), "도쿄");
        assert.equal(
          ruby.convert("東京", "html"),
          "<ruby>동경<rp>(</rp><rt>東京</rt><rp>)</rp></ruby>",
        );
        assert.equal(plain.convert("無條件降服"), "무조건항복");
        assert.equal(
          await streamAll(plain.stream(), ["無條件", "降服"]),
          "무조건항복",
        );
        assert.match(ruby.convert("無條件降服", "html"), /항복/);
      });

      test(`${format}: loaded roles preserve embedded and explicit precedence`, async () => {
        const { data, format } = await getSource();
        const override = { entries: [{ hanja: "學校", reading: "새이름" }] };
        for (const role of [undefined, "override"] as const) {
          const reference = await loadDictionary({ data, format, role });
          const converter = await load({
            dictionaries: [reference, override],
            homophoneWindow: "off",
          });
          assert.equal(
            converter.convert("學校"),
            role === "override" ? "학교" : "새이름",
          );
        }
      });
    }

    test("keeps ordered variant overrides local to each converter", async () => {
      const source = await stdictFst();
      const reference = await loadDictionary(source);
      const options = {
        sourcePolicy: "ordered",
        firstOccurrenceWindow: "per-document",
        homophoneWindow: "off",
        hanjaVariantSet: "as-dictionary",
      } as const;
      const cases = await Promise.all(["예술", "기예"].map(async (reading) => {
        const override = {
          entries: [{ hanja: "藝術", reading, requireHanja: true }],
        };
        const converter = await load({
          ...options,
          dictionaries: [override, reference],
        });
        const raw = await load({
          ...options,
          dictionaries: [override, source],
        });
        return { reading, converter, raw };
      }));

      for (const { reading, converter, raw } of cases) {
        for (const input of ["藝術 芸術", "芸術 藝術"]) {
          const expected = `${reading}(藝術) ${reading}`;
          assert.equal(converter.convert(input), expected, input);
          assert.equal(converter.convert(input), raw.convert(input), input);
        }
      }
    });

    test("snapshots mutable entries and rejects foreign handles", async () => {
      const source = { entries: [{ hanja: "東京", reading: "도쿄" }] };
      const loaded = await loadDictionary(source);
      await assert.rejects(() => loadDictionary(loaded as never), {
        code: "invalid-input",
      });
      source.entries[0].reading = "동경";
      assert.equal(
        (await load({ dictionaries: [loaded] })).convert("東京"),
        "도쿄",
      );
      assert.equal(
        (await load({ dictionaries: [await loadDictionary(source)] })).convert(
          "東京",
        ),
        "동경",
      );
      if (foreignLoad) {
        const foreign = await foreignLoad(source);
        await assert.rejects(() => load({ dictionaries: [foreign] }), {
          code: "invalid-input",
        });
      }
      await assert.rejects(
        () => loadDictionary({ format: "fst", data: new Uint8Array() }),
        { code: "dictionary-load" },
      );
    });
  });

  describe(`${name}: punctuation profiles`, () => {
    test("universal inputs, HTML references, and streamed chunks", async () => {
      for (
        const punctuation of [
          "modern",
          "traditional",
          "traditional-vertical",
        ] as const
      ) {
        const g = await load({ punctuation });
        const western = "café, world IMF, école cafe\u0301, world";
        assert.equal(g.convert(western), western);
        const source = "가&#12290;  나、「다」";
        const expected = g.convert(source, "html");
        assert.equal(
          await streamAll(g.stream("html"), Array.from(source)),
          expected,
        );
        assert.equal(
          g.convert(g.convert("가。 나、〈다〉")),
          g.convert("가。 나、〈다〉"),
        );
      }
      const g = await load({ punctuation: "modern" });
      assert.equal(g.convert("가&#12290;나", "html"), "가. 나");
      assert.equal(
        g.convert("가。 <form>나</form>", "html"),
        "가.<form>나</form>",
      );
      assert.equal(g.convert("가。\uFE0F나"), "가.\uFE0F나");
      assert.equal(g.convert("가。&#xFE0F;나", "html"), "가.&#xFE0F;나");
      assert.equal(g.convert("가&#12290;나"), "가&#12290;나");
      assert.equal(
        g.convert("1,000 3.14 Hello, world example.com"),
        "1,000 3.14 Hello, world example.com",
      );
    });
    test("normalized Markdown keeps emphasis, breaks and inline HTML boundaries", async () => {
      const g = await load({ punctuation: "modern" });
      assert.ok(
        g.convert("*끝。* 다음", "markdown").includes("<em>끝&#46;</em> 다음"),
      );
      assert.ok(
        g.convert("**\\\n끝** 다음", "markdown").includes("<strong><br />"),
      );
      assert.ok(
        g.convert("앞 <em>가。</em>나", "markdown").includes("</em> 나"),
      );
      assert.ok(
        g.convert("~~끝。~~ 다음", { format: "markdown", gfm: true }).includes(
          "<del>끝&#46;</del> 다음",
        ),
      );
    });
    test("HTML recovery and effective nested language policies", async () => {
      const g = await load({ punctuation: "modern" });
      assert.equal(
        g.convert("<div lang=en><span lang=ko>韓國。文化</span></div>", "html"),
        "<div lang=en><span lang=ko>한국. 문화</span></div>",
      );
      assert.equal(
        g.convert(
          "<span lang=en>keep<span lang=ko>가。  </span> tail。</span>",
          "html",
        ),
        "<span lang=en>keep<span lang=ko>가.  </span> tail。</span>",
      );
      for (
        const [mark, entity] of [["!", "&#33;"], ["?", "&#63;"], [
          "/",
          "&#47;",
        ]] as const
      ) {
        const custom = await load({
          punctuation: { period: { mark, after: "remove" } },
          recovery: "lenient",
        });
        assert.equal(
          custom.convert("<。--hello-->VISIBLE", "html"),
          `<${entity}--hello-->VISIBLE`,
        );
      }
    });
    test("Markdown serialization respects preserved inline HTML text", async () => {
      const modern = await load({ punctuation: "modern" }),
        preserve = await load();
      for (
        const source of [
          "앞 <script>alert(1);</script> 뒤",
          "앞 <script>let x=2**3**2;</script> 뒤",
          "앞 <style>.x { color: red; }</style> 뒤",
          "앞 <code>a&b</code> 뒤",
        ]
      ) {
        assert.equal(
          modern.convert(source, "markdown"),
          preserve.convert(source, "markdown"),
        );
      }
    });
    test("decoded Markdown entity line endings remain text", async () => {
      const g = await load({ punctuation: "modern" });
      assert.ok(
        g.convert("**&#10;[글](dest)** 다음", "markdown").includes(
          "<strong>&#10;[글](dest)</strong> 다음",
        ),
      );
    });
    test("inheritance, null, undefined and detached frozen resolved styles", async () => {
      const custom = {
        base: "modern" as const,
        comma: undefined,
        period: null,
      };
      const g = await load({ punctuation: custom });
      assert.equal(g.convert("가、나。 다"), "가, 나。 다");
      assert.equal(g.options.punctuation.period, null);
      assert.deepEqual(g.options.punctuation.comma, {
        mark: ",",
        after: "single",
      });
      assert.ok(Object.isFrozen(g.options.punctuation));
      assert.ok(Object.isFrozen(g.options.punctuation.comma));
      assert.deepEqual((await load()).options.punctuation, {
        comma: null,
        period: null,
        single: null,
        double: null,
      });
    });
    test("custom Unicode scalar marks and invalid options", async () => {
      const g = await load({
        punctuation: { period: { mark: "💬", after: "remove" } },
      });
      assert.equal(g.convert("가。 나"), "가💬나");
      for (
        const punctuation of [
          "bogus",
          null,
          { typo: true },
          { period: { mark: "xx", after: "single" } },
          { period: { mark: "\ud800", after: "single" } },
          { period: { mark: "&", after: "single" } },
          { single: { open: "〉", close: "〈" } },
          { period: { mark: ";", after: "bogus" } },
        ]
      ) {
        await assert.rejects(
          () => load({ punctuation } as unknown as GukhanmunOptions),
          (error: unknown) => error instanceof GukhanmunError && error.code === "invalid-input",
        );
      }
    });
  });

  // ── Fixture parity without a dictionary ──────────────────────────────────
  // These fixtures use use_bundled_stdict = false (Unihan fallback only), so
  // the JS load() with no dictionary matches the Rust fixture directly.
  describe(`${name}: fixture parity (no dictionary)`, () => {
    test("html/initial-sound-raw", async () => {
      const input = await readFixture("html/initial-sound-raw.input.html");
      const expected = await readFixture(
        "html/initial-sound-raw.expected.html",
      );
      const g = await load({ preset: "ko-kr" });
      assert.equal(g.convert(input, "html"), expected);
    });

    test("html/i-reon-nal", async () => {
      const input = await readFixture("html/i-reon-nal.input.html");
      const expected = await readFixture("html/i-reon-nal.expected.html");
      // disambiguation = "off" in the fixture TOML → homophoneWindow: "off"
      const g = await load({ preset: "ko-kr", homophoneWindow: "off" });
      assert.equal(g.convert(input, "html"), expected);
    });

    test("html/preservation", async () => {
      const input = await readFixture("html/preservation.input.html");
      const expected = await readFixture("html/preservation.expected.html");
      const g = await load({ preset: "ko-kr", homophoneWindow: "off" });
      assert.equal(g.convert(input, "html"), expected);
    });
  });

  // ── Fixture parity with the bundled dictionary ───────────────────────────
  // packages/stdict-fst/stdict.fst is a copy of the gukhanmun-stdict crate's
  // FST output, so loading it reproduces the Rust use_bundled_stdict path.
  describe(`${name}: bundled-dictionary parity`, () => {
    test("text/constitution-preamble matches the Rust fixture", async () => {
      const input = await readFixture("text/constitution-preamble.input.txt");
      const expected = await readFixture(
        "text/constitution-preamble.expected.txt",
      );
      const g = await load({
        preset: "ko-kr",
        dictionaries: [await stdictFst()],
      });
      assert.equal(g.convert(input, "text"), expected);
    });
  });

  // ── Dictionary-backed conversion (the headline use case) ─────────────────
  // Both backends carry the same dictionary and must convert identically.
  describe(`${name}: dictionary-backed conversion`, () => {
    for (const [backend, loadDict] of dictionaryBackends) {
      test(`${backend}: candidate defaults and positional readings agree`, async () => {
        const g = await load({
          dictionaries: [await loadDict()],
          homophoneWindow: "off",
        });
        assert.equal(
          g.convert("北京 數字 1990年代 1998年度 비率"),
          "베이징 숫자 1990년대 1998년도 비율",
        );
      });
      test(`${backend}: particle evidence uses bundled candidates in conversion and streams`, async () => {
        for (const segmentation of ["eager", "lattice"] as const) {
          for (
            const rendering of ["hangul-only", "hangul-hanja-parens"] as const
          ) {
            const g = await load({
              dictionaries: [await loadDict()],
              homophoneWindow: "off",
              segmentation,
              rendering,
            });
            if (rendering === "hangul-only") {
              assert.equal(
                g.convert("東京을 東京를 東京이다"),
                "동경을 도쿄를 동경이다",
              );
              assert.equal(g.convert("東京으로는 간다"), "동경으로는 간다");
            }
            for (
              const input of [
                "東京을",
                "東京으로는 간다",
                "東京이다",
                "東京을아아아아아아아아아아아아",
              ]
            ) {
              const expected = g.convert(input);
              assert.equal(
                await streamAll(g.stream("text"), [...input]),
                expected,
              );
              const chars = [...input];
              for (let split = 0; split <= chars.length; split++) {
                assert.equal(
                  await streamAll(g.stream("text"), [
                    chars.slice(0, split).join(""),
                    chars.slice(split).join(""),
                  ]),
                  expected,
                );
              }
            }
          }
        }
      });
      test(`${backend}: source phrases use local readings across scalar stream splits`, async () => {
        const positive = [
          ["無條件降服", "무조건항복"],
          ["無條件 降服", "무조건 항복"],
          ["무조건降服", "무조건항복"],
          ["無條件 항복", "무조건 항복"],
          ["車間距離", "차간거리"],
          ["車間 距離", "차간 거리"],
          ["江門八學士", "강문팔학사"],
          ["江門 八學士", "강문 팔학사"],
          ["乾燥警報", "건조경보"],
          ["待機行列", "대기행렬"],
          ["對角線行列", "대각선행렬"],
          ["濕性咳嗽", "습성해수"],
          ["基準乾板", "기준건판"],
          ["遊動滑車", "유동활차"],
          ["乾燥空氣", "건조공기"],
        ] as const;
        const negative = [
          ["車間", "찻간"],
          ["江門", "장먼"],
          ["사람의 大腸과 小腸", "사람의 대장과 소장"],
          ["소의 大腸과 小腸", "소의 대장과 소장"],
          ["刺殺", "자살"],
          ["降服", "강복"],
          ["降服하다", "강복하다"],
          ["無條件降服하다", "무조건강복하다"],
          ["무조건 降服하다", "무조건 강복하다"],
          ["생부에게는 降服되는", "생부에게는 강복되는"],
          ["無條件  降服", "무조건  강복"],
          ["無條件\t降服", "무조건\t강복"],
          ["無條件\n降服", "무조건\n강복"],
          ["무조건적降服", "무조건적강복"],
        ] as const;
        for (const segmentation of ["eager", "lattice"] as const) {
          const g = await load({
            dictionaries: [await loadDict()],
            homophoneWindow: "off",
            segmentation,
            html: { preserveAttributes: [{ name: "translate", value: "no" }] },
          });
          for (const [input, expected] of [...positive, ...negative]) {
            assert.equal(
              g.convert(input),
              expected,
              `${segmentation}: ${input}`,
            );
            assert.equal(
              await streamAll(g.stream("text"), Array.from(input)),
              expected,
            );
            const chars = Array.from(input);
            for (let split = 0; split <= chars.length; split++) {
              assert.equal(
                await streamAll(g.stream("text"), [
                  chars.slice(0, split).join(""),
                  chars.slice(split).join(""),
                ]),
                expected,
              );
            }
          }
          assert.equal(
            g.convert("<p>무조건</p><p>降服</p>", "html"),
            "<p>무조건</p><p>강복</p>",
          );
          assert.equal(
            g.convert('<span translate="no">무조건</span>降服', "html"),
            '<span translate="no">무조건</span>강복',
          );
          assert.equal(
            g.convert('<span translate="no">無條件降服</span>', "html"),
            '<span translate="no">無條件降服</span>',
          );
          const override = await load({
            dictionaries: [{
              entries: [{ hanja: "降服", reading: "강복" }, {
                hanja: "降服하다",
                reading: "강복하다",
              }],
            }, await loadDict()],
            homophoneWindow: "off",
            segmentation,
          });
          assert.equal(
            override.convert("無條件降服 無條件降服하다"),
            "무조건강복 무조건강복하다",
          );
        }
      });
      test(`${backend}: 漢字를 한글로 → 한자를 한글로`, async () => {
        const g = await load({ dictionaries: [await loadDict()] });
        assert.equal(g.convert("漢字를 한글로"), "한자를 한글로");
      });
    }
  });

  describe(`${name}: regenerated Open Korean Dictionary candidates`, () => {
    for (
      const [backend, generalLoader, northLoader] of [
        ["fst", opendictGeneralFst, opendictNorthKoreanFst],
        ["cdb", opendictGeneralCdb, opendictNorthKoreanCdb],
      ] as const
    ) {
      test(`${backend}: pinned competing reading survives package bytes`, async () => {
        const g = await load({
          dictionaries: [await generalLoader()],
          homophoneWindow: "off",
        });
        assert.equal(g.convert("俳句"), "하이쿠");
      });
      test(`${backend}: udon keeps the preceding hangul in mixed text`, async () => {
        const g = await load({ dictionaries: [await generalLoader()], homophoneWindow: "off" });
        assert.equal(g.convert("饂飩"), "우동");
        assert.equal(g.convert("카레饂飩"), "카레우동");
      });
      test(`${backend}: ramen names do not replace ingredient readings`, async () => {
        const g = await load({ dictionaries: [await generalLoader()], homophoneWindow: "off" });
        assert.equal(g.convert("豚骨"), "돈골");
        assert.notEqual(g.convert("醤油"), "쇼유라멘");
      });
      test(`${backend}: reads 東市 as the Silla market`, async () => {
        const g = await load({ dictionaries: [await generalLoader()], homophoneWindow: "off" });
        assert.equal(g.convert("東市"), "동시");
      });
      test(`${backend}: category priority replaces the whole candidate set`, async () => {
        const general = await generalLoader();
        const north = await northLoader();
        const nkFirst = await load({
          dictionaries: [north, general],
          preset: "ko-kp",
          homophoneWindow: "off",
        });
        const generalFirst = await load({
          dictionaries: [general, north],
          preset: "ko-kp",
          homophoneWindow: "off",
        });
        assert.equal(nkFirst.convert("齘齒 歷史"), "계치 력사");
        assert.equal(generalFirst.convert("齘齒 歷史"), "해치 역사");
        const input = "俳句 齘齒 歷史 비率 1990年代";
        assert.equal(
          await streamAll(nkFirst.stream("text"), [...input]),
          nkFirst.convert(input),
        );
      });
    }
  });

  describe(`${name}: source policies`, () => {
    const reference = {
      role: "reference" as const,
      entries: [{ hanja: "宙名", reading: "가온" }],
    };
    const loanword = {
      role: "loanword" as const,
      entries: [{ hanja: "宙名", reading: "누리" }],
    };

    test("role cooperation is independent of source array ordering", async () => {
      for (
        const dictionaries of [[loanword, reference], [reference, loanword]]
      ) {
        const g = await load({ dictionaries, homophoneWindow: "off" });
        assert.equal(g.convert("宙名"), "가온");
        assert.equal(g.options.sourcePolicy, "reference-authorized");
        assert.equal(g.options.referenceOnly, false);
      }
    });

    test("explicit profiles and ordered compatibility reach both bindings", async () => {
      for (
        const [sourcePolicy, expected] of [
          ["reference-first", "가온"],
          ["loanword-first", "누리"],
          ["ordered", "누리"],
        ] as const
      ) {
        const g = await load({
          dictionaries: [loanword, reference],
          sourcePolicy,
          homophoneWindow: "off",
        });
        assert.equal(g.convert("宙名"), expected);
        assert.equal(g.options.sourcePolicy, sourcePolicy);
        assert.equal(await streamAll(g.stream(), ["宙", "名"]), expected);
      }
      const reversed = await load({
        dictionaries: [reference, loanword],
        sourcePolicy: "ordered",
      });
      assert.equal(reversed.convert("宙名"), "가온");
    });

    test("referenceOnly filters independent loans and is visible in options", async () => {
      const g = await load({
        dictionaries: [loanword, reference],
        sourcePolicy: "loanword-first",
        referenceOnly: true,
      });
      assert.equal(g.convert("宙名"), "가온");
      assert.equal(g.options.referenceOnly, true);
      const legacy = await load({
        dictionaries: [loanword, reference],
        sourcePolicy: "ordered",
        referenceOnly: true,
      });
      assert.equal(legacy.convert("宙名"), "누리");
    });

    test("anonymous entries remain exclusive authored overrides", async () => {
      const g = await load({
        dictionaries: [loanword, reference, {
          entries: [{ hanja: "宙名", reading: "다솜" }],
        }],
      });
      assert.equal(g.convert("宙名"), "다솜");
    });

    test("byte-backed binary descriptors retain explicit roles", async () => {
      const compiled = await stdictFst();
      assert.equal(compiled.role, "reference");
      const reference = {
        role: "reference" as const,
        entries: [{ hanja: "東京", reading: "다솜" }],
      };
      const g = await load({
        dictionaries: [reference, { ...compiled, role: "override" }],
      });
      assert.equal(g.convert("東京"), "도쿄");
      const typed = compiled.data as Uint8Array<ArrayBuffer>;
      const buffer = typed.buffer.slice(
        typed.byteOffset,
        typed.byteOffset + typed.byteLength,
      );
      const copied = await load({
        dictionaries: [reference, {
          data: buffer,
          format: "fst",
          role: "override",
        }],
      });
      assert.equal(copied.convert("東京"), "도쿄");
    });

    test("invalid policy and role values produce invalid-input errors", async () => {
      for (
        const options of [
          { sourcePolicy: "guess" },
          { referenceOnly: "yes" },
          { dictionaries: [{ entries: [], role: "guess" }] },
        ]
      ) {
        await assert.rejects(
          () => load(options as never),
          (error: unknown) => error instanceof GukhanmunError && error.code === "invalid-input",
        );
      }
    });
  });

  // ── Runtime entry dictionaries ───────────────────────────────────────────
  // Entries computed in memory must reach the engine as a `MapDictionary`, with
  // no compiled artifact and no `gukhanmun-mkdict` run.
  describe(`${name}: entry dictionaries`, () => {
    test("builds a dictionary from entries alone", async () => {
      const g = await load({
        dictionaries: [{ entries: [{ hanja: "東京", reading: "도쿄" }] }],
      });
      assert.equal(g.convert("東京"), "도쿄");
      // Without a dictionary the same input falls back per character.
      const fallback = await load({ dictionaries: [] });
      assert.equal(fallback.convert("東京"), "동경");
    });

    test("authored entries override cooperative references regardless of array position", async () => {
      const compiled = await stdictFst();
      const overridden = await load({
        dictionaries: [
          { entries: [{ hanja: "東京", reading: "동경" }] },
          compiled,
        ],
      });
      assert.equal(overridden.convert("東京"), "동경");
      // stdict carries 東京 as 도쿄 (preference 30) and 동경 (preference 10).
      const original = await load({
        dictionaries: [compiled, {
          entries: [{ hanja: "東京", reading: "동경" }],
        }],
      });
      assert.equal(original.convert("東京"), "동경");
      const ordered = await load({
        sourcePolicy: "ordered",
        dictionaries: [compiled, {
          entries: [{ hanja: "東京", reading: "동경" }],
        }],
      });
      assert.equal(ordered.convert("東京"), "도쿄");
    });

    test("repeated keys keep competing readings and particle evidence picks one", async () => {
      const entries = [
        { hanja: "東京", reading: "동경" },
        { hanja: "東京", reading: "도쿄", preference: 10 },
      ];
      for (const order of [entries, [...entries].reverse()]) {
        const g = await load({ dictionaries: [{ entries: order }] });
        assert.equal(g.convert("東京"), "도쿄");
        assert.equal(g.convert("東京을"), "동경을");
        assert.equal(g.convert("東京를"), "도쿄를");
      }
    });

    test("suffixReading supplies the non-word-initial form", async () => {
      const g = await load({
        dictionaries: [
          {
            entries: [{
              hanja: "年代",
              reading: "연대",
              suffixReading: "년대",
            }],
          },
        ],
      });
      assert.equal(g.convert("1990年代"), "1990년대");
      assert.equal(g.convert("年代"), "연대");
    });

    test("class instances exposing fields through getters are honoured", async () => {
      class Entry {
        readonly hanja = "年代";
        readonly reading = "연대";
        get suffixReading(): string {
          return "년대";
        }
        get preference(): number {
          return 5;
        }
      }
      const g = await load({ dictionaries: [{ entries: [new Entry()] }] });
      assert.equal(g.convert("1990年代"), "1990년대");
      assert.equal(g.convert("年代"), "연대");
    });

    test("entry marks drive glosses in every render mode", async () => {
      const hangulOnly = await load({
        dictionaries: [{
          entries: [{ hanja: "庫間", reading: "곳간", requireHanja: true }],
        }],
        homophoneWindow: "off",
      });
      assert.equal(hangulOnly.convert("庫間"), "곳간(庫間)");
      const original = await load({
        dictionaries: [{
          entries: [{ hanja: "庫間", reading: "곳간", requireHangul: true }],
        }],
        rendering: "original",
        homophoneWindow: "off",
      });
      assert.equal(original.convert("庫間"), "庫間(곳간)");
    });

    test("an empty entry list contributes nothing", async () => {
      const compiled = await stdictFst();
      const withEmpty = await load({
        dictionaries: [{ entries: [] }, compiled],
      });
      const alone = await load({ dictionaries: [compiled] });
      const input = "漢字를 한글로 東京 1990年代";
      assert.equal(withEmpty.convert(input), alone.convert(input));
      assert.equal(
        await streamAll(withEmpty.stream("text"), [...input]),
        alone.convert(input),
      );
    });

    test("invalid entry lists reject with invalid-input", async () => {
      const invalid: unknown[] = [
        { entries: "not-an-array" },
        { entries: [{ hanja: "", reading: "가" }] },
        { entries: [{ hanja: "漢", reading: "" }] },
        { entries: [{ hanja: "漢", reading: "한", suffixReading: "" }] },
        { entries: [{ hanja: "漢" }] },
        { entries: [{ hanja: "漢", reading: "한", preference: -1 }] },
        { entries: [{ hanja: "漢", reading: "한", preference: 1.5 }] },
        { entries: [{ hanja: "漢", reading: "한", preference: Number.NaN }] },
        { entries: [null] },
        { entries: [{ hanja: 1, reading: "한" }] },
        { format: "fst", data: new Uint8Array(), entries: [] },
        null,
      ];
      for (const source of invalid) {
        await assert.rejects(
          () => load({ dictionaries: [source as never] }),
          (error: unknown) => error instanceof GukhanmunError && error.code === "invalid-input",
        );
      }
    });

    test("per-entry errors name the offending entry index", async () => {
      const cases: readonly (readonly [unknown[], number])[] = [
        [[{ hanja: "漢", reading: "한" }, { hanja: "漢" }], 1],
        [[{ hanja: "漢", reading: "한" }, null], 1],
        [
          [
            { hanja: "漢", reading: "한" },
            { hanja: "漢", reading: "한", preference: -1 },
          ],
          1,
        ],
        [
          [
            { hanja: "漢", reading: "한" },
            { hanja: "漢", reading: "한", preference: 1.5 },
          ],
          1,
        ],
        [[{ hanja: "漢", reading: "한", preference: Number.NaN }], 0],
        [[{ hanja: "漢", reading: "한", suffixReading: "" }], 0],
      ];
      for (const [entries, index] of cases) {
        await assert.rejects(
          () => load({ dictionaries: [{ entries } as never] }),
          (error: unknown) =>
            error instanceof GukhanmunError &&
            error.code === "invalid-input" &&
            error.message.includes(`entry ${index}`),
        );
      }
    });
  });

  // ── Render modes ─────────────────────────────────────────────────────────
  describe(`${name}: render modes`, () => {
    test("ignores dictionary-required hanja without hiding source glosses", async () => {
      const dictionary = await loadDictionary({
        entries: [{ hanja: "憂鬱症", reading: "우울증", requireHanja: true }],
      });
      const options = { dictionaries: [dictionary], homophoneWindow: "off" } as const;
      const normal = await load(options);
      const plain = await load({ ...options, ignoreDictionaryRequiredHanja: true });
      assert.equal(normal.options.ignoreDictionaryRequiredHanja, false);
      assert.equal(plain.options.ignoreDictionaryRequiredHanja, true);
      assert.equal(plain.convert("憂鬱症"), "우울증");
      assert.equal(normal.convert("憂鬱症"), "우울증(憂鬱症)");
      const input = "<p>憂鬱症(우울증) 憂鬱症</p>";
      assert.equal(
        await streamAll(plain.stream("html"), [...input]),
        "<p>우울증(憂鬱症) 우울증</p>",
      );
    });

    test("hangul-hanja-parens glosses with the source hanja", async () => {
      const g = await load({
        dictionaries: [await stdictFst()],
        rendering: "hangul-hanja-parens",
      });
      assert.equal(g.convert("漢字"), "한자(漢字)");
    });

    test("annotation granularity applies to the native renderer", async () => {
      const options = {
        rendering: "ruby-on-hanja",
        dictionaries: [{
          entries: [
            { hanja: "半달形", reading: "반달형" },
            { hanja: "甲가乙", reading: "나가가다" },
          ],
        }],
      } as const;
      for (const annotationGranularity of [undefined, "word"] as const) {
        const whole = await load(
          annotationGranularity === undefined ? options : { ...options, annotationGranularity },
        );
        assert.equal(whole.options.annotationGranularity, "word");
        assert.equal(whole.convert("半달形"), "半달形(반달형)");
      }
      const split = await load({
        ...options,
        annotationGranularity: "hanja-run",
      });
      assert.equal(split.options.annotationGranularity, "hanja-run");
      assert.equal(split.convert("半달形"), "半(반)달形(형)");
      assert.equal(split.convert("甲가乙"), "甲가乙(나가가다)");
      const input = "<p>半달形</p>";
      const expected = "<p><ruby>半<rp>(</rp><rt>반</rt><rp>)</rp></ruby>달" +
        "<ruby>形<rp>(</rp><rt>형</rt><rp>)</rp></ruby></p>";
      assert.equal(split.convert(input, "html"), expected);
      assert.equal(await streamAll(split.stream("html"), [...input]), expected);
      await assert.rejects(
        () => load({ ...options, annotationGranularity: "character" as never }),
        (error: unknown) =>
          error instanceof GukhanmunError &&
          error.code === "invalid-input" &&
          error.message.includes("annotationGranularity"),
      );
    });

    test("variant recognition and output sets are shared by every binding", async () => {
      const dictionary = await stdictFst();
      const canonical = await load({
        dictionaries: [dictionary],
        rendering: "original",
      });
      const shinjitai = await load({
        dictionaries: [dictionary],
        rendering: "original",
        hanjaVariantSet: "shinjitai",
      });
      assert.equal(canonical.convert("芸術"), "藝術");
      assert.equal(shinjitai.convert("芸術"), "芸術");
      assert.equal(shinjitai.options.hanjaVariantSet, "shinjitai");
    });
  });

  // ── Format coverage ──────────────────────────────────────────────────────
  describe(`${name}: format coverage`, () => {
    test("text is the default format", async () => {
      const g = await load({ dictionaries: [await stdictFst()] });
      assert.equal(g.convert("漢字"), g.convert("漢字", "text"));
    });

    test("markdown converts prose but leaves code fences untouched", async () => {
      const g = await load({ dictionaries: [await stdictFst()] });
      const out = g.convert("學校\n\n```\n學校\n```\n", "markdown");
      // The leading prose 學校 converts to 학교; the fenced 學校 is preserved
      // verbatim (the adapter emits fenced content as Verbatim).
      assert.match(out, /^학교/);
      assert.ok(out.includes("學校"), "fenced hanja must be preserved");
    });
  });

  // ── Streaming equivalence ────────────────────────────────────────────────
  // Concatenated stream output equals convert() on the full input, regardless
  // of how the input is split into chunks.
  describe(`${name}: streaming equivalence`, () => {
    test("single-character chunks produce same output as convert()", async () => {
      const input = await readFixture("html/initial-sound-raw.input.html");
      const g = await load({ preset: "ko-kr" });
      const expected = g.convert(input, "html");
      const actual = await streamAll(g.stream("html"), [...input]);
      assert.equal(actual, expected);
    });

    test("two equal halves produce same output as convert()", async () => {
      const input = await readFixture("html/i-reon-nal.input.html");
      const g = await load({ preset: "ko-kr", homophoneWindow: "off" });
      const expected = g.convert(input, "html");
      const mid = Math.floor(input.length / 2);
      const actual = await streamAll(g.stream("html"), [
        input.slice(0, mid),
        input.slice(mid),
      ]);
      assert.equal(actual, expected);
    });
  });

  // ── Resolved options ─────────────────────────────────────────────────────
  describe(`${name}: resolved options`, () => {
    test("ko-kr defaults are exposed on the instance", async () => {
      const g = await load({ preset: "ko-kr", homophoneWindow: "off" });
      assert.equal(g.options.preset, "ko-kr");
      assert.equal(g.options.homophoneWindow, "off");
      assert.equal(g.options.initialSoundLaw, true);
      assert.equal(g.options.collapseRedundantParens, true);
      assert.equal(typeof g.options.rendering, "string");
    });

    test("ko-kp disables initial sound law and homophone window", async () => {
      const g = await load({ preset: "ko-kp" });
      assert.equal(g.options.preset, "ko-kp");
      assert.equal(g.options.initialSoundLaw, false);
      assert.equal(g.options.homophoneWindow, "off");
    });
  });

  // ── Redundant parenthetical collapsing ───────────────────────────────────
  describe(`${name}: redundant parenthetical collapsing`, () => {
    test("collapses an explicit reading gloss by default", async () => {
      // 蔣介石 converts to 장개석 via the per-character fallback, so the matching
      // parenthetical collapses without needing a dictionary.
      const g = await load({ homophoneWindow: "off" });
      assert.equal(g.convert("蔣介石(장개석)"), "장개석(蔣介石)");
    });

    test("collapseRedundantParens: false keeps the parenthetical", async () => {
      const g = await load({
        homophoneWindow: "off",
        collapseRedundantParens: false,
      });
      assert.equal(g.options.collapseRedundantParens, false);
      assert.equal(g.convert("蔣介石(장개석)"), "장개석(장개석)");
    });
  });

  // ── Error handling ───────────────────────────────────────────────────────
  describe(`${name}: error handling`, () => {
    test("an unknown preset rejects with a coded GukhanmunError", async () => {
      await assert.rejects(
        () => load({ preset: "invalid-preset" as never }),
        (err: unknown) => {
          assert.ok(err instanceof GukhanmunError);
          assert.equal(typeof err.code, "string");
          assert.ok(err.code.length > 0, "error code must be non-empty");
          return true;
        },
      );
    });
  });
}
