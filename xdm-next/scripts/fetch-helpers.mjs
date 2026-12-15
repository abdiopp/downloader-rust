// Puts the helper programs (yt-dlp, ffmpeg, Deno) that ship inside the
// installer into desktop/src-tauri/helpers. Runs by itself before `tauri dev`
// and `tauri build`; files already there with the right checksum are kept.
//
// Versions and SHA-256 checksums are pinned in helpers.json. To move to newer
// ones, change that file.
import { createHash } from "node:crypto";
import { mkdir, readFile, readdir, rename, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const dest = join(here, "../desktop/src-tauri/helpers");

// Tauri says what it is building for, which may not be this computer.
const env = process.env;
const platform =
  env.TAURI_ENV_PLATFORM === "darwin" ? "macos"
  : env.TAURI_ENV_PLATFORM ?? { darwin: "macos", win32: "windows" }[process.platform];
const arch = env.TAURI_ENV_ARCH ?? { arm64: "aarch64", x64: "x86_64" }[process.arch];
const target = `${platform}-${arch}`;

const sha256 = (data) => createHash("sha256").update(data).digest("hex");

await mkdir(dest, { recursive: true });
const helpers = JSON.parse(await readFile(join(here, "helpers.json"), "utf8"));
const manifest = {};

for (const [name, h] of Object.entries(helpers)) {
  const entry = h.files[target];
  if (!entry) {
    console.error(`No ${name} build is listed for ${target} in helpers.json`);
    process.exit(1);
  }
  const [remote, want] = entry;
  const file = name + (remote.endsWith(".zip") ? ".zip" : ".tar.xz");
  manifest[name] = { version: h.version, file, sha256: want, license: h.license, source: h.source };

  const path = join(dest, file);
  const have = await readFile(path).then(sha256, () => null);
  if (have === want) {
    console.log(`${name} ${h.version} (${target}) is ready`);
    continue;
  }
  console.log(`Downloading ${name} ${h.version} for ${target}…`);
  const res = await fetch(h.base + remote);
  if (!res.ok) throw new Error(`${remote}: HTTP ${res.status}`);
  const data = Buffer.from(await res.arrayBuffer());
  const got = sha256(data);
  if (got !== want) throw new Error(`${remote}: checksum is ${got}, expected ${want}`);
  await writeFile(`${path}.tmp`, data);
  await rename(`${path}.tmp`, path);
}

// Nothing from another platform may end up in the installer.
const keep = new Set(["manifest.json", ...Object.values(manifest).map((m) => m.file)]);
for (const f of await readdir(dest)) if (!keep.has(f)) await rm(join(dest, f), { recursive: true });
await writeFile(join(dest, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
