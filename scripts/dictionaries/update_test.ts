// Gukhanmun: Tests reversible offline dictionary updates and stable fragments.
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

import { configuration } from "./changelog_fixture.ts";
import { readLayout } from "./changelog.ts";
import type { ChangelogLayout } from "./changelog.ts";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import {
  data,
  fragments,
  hash,
  json,
  kinds,
  noticeFiles,
  outputFiles,
  updatePaths,
} from "./model.ts";
import type { DictionaryProfile } from "./changelog.ts";
import { mappingReport, run, update } from "./update.ts";
import type { Run, Source } from "./update.ts";
const project = fileURLToPath(new URL("../../", import.meta.url));
const encoder = new TextEncoder();
const old = encoder.encode("hanja\thangul\n甲\t갑\n乙\t을\n");
const revised = encoder.encode("hanja\thangul\n甲\t가\n甲\t갑\n丙\t병\n");
async function fixture(layout: ChangelogLayout, profile: DictionaryProfile) {
  const root = await Deno.makeTempDir();
  await Deno.copyFile(`${project}/mise.toml`, `${root}/mise.toml`);
  await Deno.writeTextFile(`${root}/sacho.toml`, configuration(layout));
  for (const path of ["Cargo.toml", "Cargo.lock", "scripts/dictionaries/interface.json"]) {
    await Deno.mkdir(`${root}/${path.split("/").slice(0, -1).join("/")}`, { recursive: true });
    await Deno.writeTextFile(
      `${root}/${path}`,
      path.endsWith("interface.json") ? JSON.stringify({ version: 1, profile }) : "synthetic",
    );
  }
  await Deno.mkdir(`${root}/changes.d`);
  await Deno.writeTextFile(`${root}/changes.d/next`, "99.0.0\n");
  await Deno.writeTextFile(
    `${root}/CHANGES.md`,
    "Gukhanmun changelog\n==================\n\n<!-- sacho:unreleased:begin -->\n\n<!-- sacho:unreleased:end -->\n",
  );
  for (const kind of kinds) {
    await Deno.mkdir(`${root}/${data(kind)}`, { recursive: true });
    await Deno.writeFile(
      `${root}/${data(kind)}/metadata.json`,
      json({
        source: `${kind}-json-20260603`,
        build_date: "2026-06-03T00:00:00Z",
        license: "synthetic",
      }),
    );
    for (const name of outputFiles(kind, profile)) {
      await Deno.writeFile(
        `${root}/${data(kind)}/${name}`,
        name === "phrase-evidence.json"
          ? json({
            schema_version: 1,
            policy_version: 1,
            rules: [{
              source_ids: [1],
              chunks: [{ reading: new TextDecoder().decode(old), spellings: [{ key: "霧川" }] }],
            }],
          })
          : name === "phrase-manifest.json"
          ? json({
            schema_version: 1,
            policy_version: 1,
            records: [{
              source_id: 1,
              word: "무천",
              original_spellings: ["霧川"],
              outcome: new TextDecoder().decode(old),
            }],
          })
          : name === "source-evidence.json"
          ? json({
            schema_version: 1,
            role: "reference",
            entries: { "霧川": [{ reading: new TextDecoder().decode(old) }] },
          })
          : old,
      );
    }
    for (const path of fragments(kind, layout)) {
      await Deno.mkdir(`${root}/${path.slice(0, path.lastIndexOf("/"))}`, { recursive: true });
      const section = path.replace(/^changes.d\//, "").replace(/\/[^/]+$/, "").replace(
        /^rust\//,
        "crates/",
      ).replace(/^javascript\//, "packages/");
      await Deno.mkdir(`${root}/${section}`, { recursive: true });
      await Deno.writeTextFile(`${root}/${path}`, " - Preserved independent note. [[#29]]\n");
    }
  }
  for (const path of noticeFiles(profile)) {
    await Deno.mkdir(`${root}/${path.split("/").slice(0, -1).join("/")}`, { recursive: true });
    await Deno.writeTextFile(
      `${root}/${path}`,
      "Attribution\n===========\n\n - Snapshot: *전체 내려받기\\_표준국어대사전\\_JSON\\_20260606.zip*\n - Snapshot: *전체 내려받기\\_우리말샘\\_json\\_20260603.zip*\n",
    );
  }
  const sources = Object.fromEntries(kinds.map((kind) => [kind, {
    status: "downloaded",
    source: {
      version: 1,
      dictionary: kind,
      source_url: `https://example.test/${kind}/download`,
      link_key: "123",
      archive_sha256: "a".repeat(64),
      archive_date: "2026-10-12",
      archive_filename: kind === "stdict"
        ? "전체내려받기_표준국어대사전_json_20261006.zip"
        : "전체 내려받기_우리말샘_JSON_20261012.zip",
    } as Source,
  }]));
  return { root, sources };
}
async function snapshot(root: string, profile: DictionaryProfile) {
  return await Promise.all(
    updatePaths(await readLayout(root), profile).map(async (path) => {
      try {
        return [path, await hash(await Deno.readFile(`${root}/${path}`))];
      } catch (e) {
        if (e instanceof Deno.errors.NotFound) return [path, null];
        throw e;
      }
    }),
  );
}
Deno.test("reports preserve full candidate row groups", async () => {
  assert.deepEqual(await mappingReport(old, revised), {
    sha256: await hash(revised),
    rows: 3,
    keys: 2,
    added: 1,
    removed: 1,
    changed: 1,
  });
});
async function transactionCase(layout: ChangelogLayout, profile: DictionaryProfile): Promise<void> {
  const { root, sources } = await fixture(layout, profile);
  let fail: "none" | "extract" | "format" = "none";
  const execute: Run = async (cmd, args, cwd, env = {}) => {
    if (cmd === "python" && args.includes("validate")) {
      return JSON.stringify({ version: 1, dictionaries: sources });
    }
    if (cmd === "mise" && args[0] === "run") {
      if (fail === "extract" && args[1] === "opendict-extract") {
        throw new Error("synthetic candidate set changed");
      }
      const kind = args[1] === "stdict-extract" ? "stdict" : "opendict";
      assert.equal(env.GUKHANMUN_OPENDICT_AUDIT_COVERAGE, kind === "opendict" ? "1" : undefined);
      for (const name of outputFiles(kind, profile)) {
        await Deno.writeFile(
          `${env.GUKHANMUN_DICTS_OUTPUT_DIR}/${name}`,
          name === "phrase-evidence.json"
            ? json({
              schema_version: 1,
              policy_version: 1,
              rules: [{
                source_ids: [1],
                chunks: [{
                  reading: new TextDecoder().decode(revised),
                  spellings: [{ key: "霧川" }],
                }],
              }],
            })
            : name === "phrase-manifest.json"
            ? json({
              schema_version: 1,
              policy_version: 1,
              records: [{
                source_id: 1,
                word: "무천",
                original_spellings: ["霧川"],
                outcome: new TextDecoder().decode(revised),
              }],
            })
            : name === "source-evidence.json"
            ? json({
              schema_version: 1,
              role: "reference",
              entries: { "霧川": [{ reading: new TextDecoder().decode(revised) }] },
            })
            : revised,
        );
      }
      return "";
    }
    if (cmd === "mise" && args.includes("hongdown") && fail === "format") {
      throw new Error("synthetic formatter failure");
    }
    return await run(cmd, args, cwd, { ...env, MISE_TRUSTED_CONFIG_PATHS: root });
  };
  try {
    // Make the starting fixture a valid materialized Sacho tree.
    await run("mise", ["exec", "--", "sacho", "sync", "--force"], root, {
      MISE_TRUSTED_CONFIG_PATHS: root,
    });
    await run("mise", ["exec", "--", "sacho", "fmt"], root, { MISE_TRUSTED_CONFIG_PATHS: root });
    const before = await snapshot(root, profile);
    fail = "extract";
    await assert.rejects(() => update(root, "/unused", execute), /candidate set changed/);
    assert.deepEqual(await snapshot(root, profile), before);
    fail = "format";
    await assert.rejects(() => update(root, "/unused", execute), /formatter failure/);
    assert.deepEqual(await snapshot(root, profile), before);
    fail = "none";
    const result = await update(root, "/unused", execute);
    assert.equal(result.status, "updated");
    assert.match(result.summary, /1 added, 1 removed, 1 changed/);
    if (profile === "current") {
      const notice = await Deno.readTextFile(`${root}/NOTICE.md`);
      assert.ok(notice.includes("전체내려받기\\_표준국어대사전\\_json\\_20261006.zip"));
    }
    const metadata = JSON.parse(await Deno.readTextFile(`${root}/${data("stdict")}/metadata.json`));
    assert.equal(metadata.build_date, "2026-10-12T00:00:00Z");
    for (const kind of kinds) {
      const text = await Deno.readTextFile(`${root}/${fragments(kind, layout)[0]}`);
      assert.match(text, /Preserved independent note/);
      assert.equal((text.match(/Updated the bundled/g) ?? []).length, 1);
    }
    const after = await snapshot(root, profile);
    assert.equal((await update(root, "/unused", execute)).status, "unchanged");
    assert.deepEqual(await snapshot(root, profile), after);
    // Recipe-only drift re-extracts but does not produce a provenance PR.
    await Deno.writeTextFile(`${root}/Cargo.toml`, "changed unrelated code inputs");
    assert.equal((await update(root, "/unused", execute)).status, "unchanged");
    assert.deepEqual(await snapshot(root, profile), after);
    // A re-issued identifier with unchanged data is provenance-only. An empty
    // notice list must never invoke Hongdown on the entire repository.
    const unrelated = "#   Keep this unrelated Markdown byte for byte\n";
    await Deno.writeTextFile(`${root}/unrelated.md`, unrelated);
    sources.stdict.source.source_url = "https://example.test/standard/download";
    assert.equal((await update(root, "/unused", execute)).status, "updated");
    assert.equal((await update(root, "/unused", execute)).status, "unchanged");
    sources.stdict.source.link_key = "456";
    assert.equal((await update(root, "/unused", execute)).status, "updated");
    assert.equal(await Deno.readTextFile(`${root}/unrelated.md`), unrelated);
    // Skips are revalidated against this root, never trusted from the collector.
    sources.stdict = {
      status: "unchanged",
      source: { ...sources.stdict.source, link_key: "999" },
    };
    await assert.rejects(() => update(root, "/unused", execute), /skipped source/);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}
for (
  const [layout, profile] of [
    ["legacy", "current"],
    ["language", "current"],
    ["legacy", "legacy-tsv"],
  ] as const
) {
  Deno.test(`${layout}/${profile}: two-dictionary transaction, idempotent fragments and rollback after formatter failure`, () =>
    transactionCase(layout, profile));
}

Deno.test("local collection helper accepts filesystem paths with spaces", async () => {
  const root = await Deno.makeTempDir({ prefix: "dictionary checkout " });
  try {
    await Deno.copyFile(`${project}/scripts/dictionaries/local.ts`, `${root}/local.ts`);
    await Deno.writeTextFile(
      `${root}/collect.py`,
      'import pathlib,sys\nassert sys.argv[1] == "collect"\npathlib.Path(sys.argv[2]).write_text("synthetic collector reached")\n',
    );
    const result = await new Deno.Command("deno", {
      args: ["run", "-A", `${root}/local.ts`, `${root}/result`],
      cwd: root,
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.ok(result.success, new TextDecoder().decode(result.stderr));
    assert.equal(await Deno.readTextFile(`${root}/result`), "synthetic collector reached");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("JSONL mapping reports do not skip the first record", async () => {
  const before = encoder.encode(
    '{"alias":"甲","reading":"갑","kind":"recognition"}\n' +
      '{"alias":"乙","reading":"을","kind":"recognition"}\n',
  );
  const after = encoder.encode(
    '{"alias":"甲","reading":"갑","kind":"lexical"}\n' +
      '{"alias":"乙","reading":"을","kind":"recognition"}\n',
  );
  assert.deepEqual(await mappingReport(before, after, "aliases-manifest.jsonl"), {
    sha256: await hash(after),
    rows: 2,
    keys: 2,
    added: 0,
    removed: 0,
    changed: 1,
  });
});

Deno.test("source evidence mapping reports compare complete contributor groups", async () => {
  const document = (ids: number[]) =>
    encoder.encode(
      JSON.stringify({
        schema_version: 1,
        role: "reference",
        entries: { "霧川": [{ reading: "무천", contributors: ids }] },
      }),
    );
  const report = await mappingReport(document([7]), document([7, 8]), "source-evidence.json");
  assert.equal(report.keys, 1);
  assert.equal(report.rows, 1);
  assert.equal(report.changed, 1);
  assert.equal(report.added, 0);
  assert.equal(report.removed, 0);
});

Deno.test("source evidence audits distinguish adjacent u64 IDs above JavaScript precision", async () => {
  const document = (id: string) =>
    encoder.encode(
      `{"schema_version":1,"role":"reference","entries":{"霧川":[{"reading":"무천","contributors":[{"word_id":${id},"sense_id":${id}}]}]}}`,
    );
  const report = await mappingReport(
    document("9007199254740992"),
    document("9007199254740993"),
    "source-evidence.json",
  );
  assert.equal(report.changed, 1);
  assert.equal(report.keys, 1);
  assert.equal(report.rows, 1);
  const unchanged = await mappingReport(
    document("18446744073709551615"),
    document("18446744073709551615"),
    "source-evidence.json",
  );
  assert.equal(unchanged.changed, 0);
});

Deno.test("phrase rules and audit records preserve exact u64 witnesses and reject unsupported versions", async () => {
  for (const name of ["phrase-evidence.json", "phrase-manifest.json"]) {
    const document = (id: string, version = 1, policy = 1) =>
      encoder.encode(
        name === "phrase-evidence.json"
          ? `{"schema_version":${version},"policy_version":${policy},"rules":[{"source_ids":[${id}],"chunks":[{"reading":"무천","spellings":[{"key":"霧川"}]}],"terminal_extensions":[{"witnesses":[{"parent":${id},"child":${id}}]}]}]}`
          : `{"schema_version":${version},"policy_version":${policy},"limits":{"max_rules":65536},"records":[{"source_id":${id},"word":"무천","original_spellings":["霧川"],"outcome":"admitted"}]}`,
      );
    const report = await mappingReport(
      document("9007199254740992"),
      document("9007199254740993"),
      name,
    );
    assert.equal(report.changed, 1);
    assert.equal(report.keys, 2);
    assert.equal(report.rows, 2);
    assert.equal(
      (await mappingReport(
        document("18446744073709551615"),
        document("18446744073709551615"),
        name,
      )).changed,
      0,
    );
    await assert.rejects(
      () => mappingReport(document("1"), document("1", 2), name),
      /schema version/,
    );
    await assert.rejects(
      () => mappingReport(document("1"), document("1", 1, 2), name),
      /policy version/,
    );
    await assert.rejects(
      () =>
        mappingReport(
          document("1"),
          encoder.encode('{"schema_version":1,"policy_version":1}'),
          name,
        ),
      /invalid phrase/,
    );
  }
  await assert.rejects(
    () =>
      mappingReport(
        encoder.encode('{"schema_version":1,"entries":{}}'),
        encoder.encode('{"schema_version":2,"entries":{}}'),
        "source-evidence.json",
      ),
    /schema version/,
  );
});

Deno.test("terminal parent and child word ID audits are independently lossless", async () => {
  const document = (parent: string, child: string) =>
    encoder.encode(
      `{"schema_version":1,"policy_version":1,"rules":[{"source_ids":[1],"chunks":[{"reading":"무천","spellings":[{"key":"霧川"}]}],"terminal_extensions":[{"witnesses":[{"parent":${parent},"child":${child}}]}]}]}`,
    );
  const base = document("9007199254740992", "9007199254740992");
  for (
    const after of [
      document("9007199254740993", "9007199254740992"),
      document("9007199254740992", "9007199254740993"),
    ]
  ) {
    assert.equal((await mappingReport(base, after, "phrase-evidence.json")).changed, 1);
  }
});
