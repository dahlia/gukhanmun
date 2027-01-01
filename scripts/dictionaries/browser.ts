// Gukhanmun: Refreshes bundled dictionaries through an interactive NIKL login.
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

import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, type Page } from "npm:playwright@1.66.1";
import { update } from "./update.ts";

const project = fileURLToPath(new URL("../../", import.meta.url));
const hub = "https://kdict.korean.go.kr";
const dictionaries = [
  {
    kind: "opendict",
    listing: "https://opendict.korean.go.kr/member/memberDownloadList",
    endpoint: "https://opendict.korean.go.kr/member/fileDownload",
    callback: "fnCmdDowndload",
  },
  {
    kind: "stdict",
    listing: `${hub}/standard/mypage/download/downloadList.do`,
    endpoint: `${hub}/standard/common/download.do`,
    callback: "fnDownloadFile",
  },
] as const;
const loginTimeout = 5 * 60_000;
const attachmentTimeout = 60_000;

async function downloadDictionary(
  page: Page,
  directory: string,
  dictionary: typeof dictionaries[number],
) {
  await page.goto(dictionary.listing);
  const name = /JSON\s*전체\s*내려받기/i;
  const control = page.getByRole("link", { name }).or(page.getByRole("button", { name }));
  await control.waitFor({ timeout: attachmentTimeout });

  const [download, linkKey] = await Promise.all([
    page.waitForEvent("download", { timeout: attachmentTimeout }),
    control.evaluate((element, { callback, origin, kind }) => {
      // Read the action and click the same element before the listing can change.
      const action = (element.getAttribute("href") ?? "") +
        (element.getAttribute("onclick") ?? "");
      const match = action.match(new RegExp(`\\b${callback}\\(['"]([1-9][0-9]*)['"]\\)`));
      if (
        !match || element.ownerDocument.location.origin !== origin ||
        !("click" in element) || typeof element.click !== "function"
      ) {
        throw new Error(`Unexpected ${kind} download link`);
      }
      element.click();
      return match[1];
    }, {
      callback: dictionary.callback,
      origin: new URL(dictionary.listing).origin,
      kind: dictionary.kind,
    }),
  ]);
  if (download.url() !== dictionary.endpoint) {
    throw new Error(`Unexpected ${dictionary.kind} download endpoint`);
  }
  await download.saveAs(join(directory, `${dictionary.kind}.zip`));
  return {
    link_key: linkKey,
    filename: decodeURIComponent(download.suggestedFilename()),
    url: dictionary.endpoint,
  };
}

async function collect(directory: string) {
  const browser = await chromium.launch({ headless: false });
  try {
    const context = await browser.newContext({ acceptDownloads: true, locale: "ko-KR" });
    const page = await context.newPage();
    await page.goto(`${hub}/login?loginReq=new`);
    console.error("Sign in to the National Institute of Korean Language in the browser.");
    await page.waitForURL((url) => url.origin === hub && url.pathname === "/main", {
      timeout: loginTimeout,
    });

    const downloads = [];
    for (const dictionary of dictionaries) {
      downloads.push([dictionary.kind, await downloadDictionary(page, directory, dictionary)]);
    }
    return Object.fromEntries(downloads);
  } finally {
    await browser.close();
  }
}

async function prepare(directory: string) {
  const downloads = await collect(directory);
  const downloadsFile = join(directory, "downloads.json");
  await Deno.writeTextFile(downloadsFile, JSON.stringify(downloads));
  const result = await new Deno.Command("python", {
    args: [
      "-B",
      fileURLToPath(new URL("./collect.py", import.meta.url)),
      "prepare-browser",
      directory,
      downloadsFile,
    ],
    stdin: "null",
    stderr: "inherit",
    stdout: "inherit",
  }).output();
  if (!result.success) throw new Error("Browser downloads did not pass archive validation");
}

if (Deno.args.length > 1) throw new Error("Expected at most one collection output directory");
const output = Deno.args[0];
if (output !== undefined) await Deno.mkdir(output, { mode: 0o700 });
const directory = output ?? await Deno.makeTempDir({ prefix: "gukhanmun-dictionaries-" });
let keepCollection = false;
try {
  await prepare(directory);
  if (output !== undefined) {
    keepCollection = true;
    console.log(`Validated dictionary collection saved to ${output}`);
  } else {
    console.log((await update(project, directory)).summary);
  }
} finally {
  if (!keepCollection) await Deno.remove(directory, { recursive: true });
}
