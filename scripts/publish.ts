// Publishes each public package whose version npm doesn't have yet. `--dry-run` publishes nothing.
//
// `bun pm pack` writes real versions in place of `workspace:`. npm publishes the tarballs, because
// `bun publish` can't use trusted publishing: https://github.com/oven-sh/bun/issues/22423
import { mkdtemp } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { $, Glob } from "bun";

type Package = {
  dir: string;
  name: string;
  version: string;
  private?: boolean;
  dependencies?: Record<string, string>;
  peerDependencies?: Record<string, string>;
};

const root = join(import.meta.dir, "..");
const dryRun = process.argv.includes("--dry-run") ? ["--dry-run"] : [];

async function publicPackages(): Promise<Package[]> {
  const packages: Package[] = [];
  for await (const path of new Glob("packages/*/package.json").scan(root)) {
    const manifest = await Bun.file(join(root, path)).json();
    if (!manifest.private) packages.push({ ...manifest, dir: join(root, path, "..") });
  }
  return packages;
}

/** Orders the packages so that each comes after the ones it needs. So npm never has one without the others. */
function dependenciesFirst(packages: Package[]): Package[] {
  const ordered = new Set<Package>();
  function add(pkg: Package) {
    const needs = { ...pkg.dependencies, ...pkg.peerDependencies };
    for (const other of packages) if (other.name in needs && !ordered.has(other)) add(other);
    ordered.add(pkg);
  }
  packages.forEach(add);
  return [...ordered];
}

async function isPublished({ name, version }: Package): Promise<boolean> {
  const response = await fetch(`https://registry.npmjs.org/${name}/${version}`);
  if (response.ok) return true;
  if (response.status === 404) return false;
  throw new Error(`npm answered ${response.status} when asked for ${name}@${version}`);
}

const tarballs = await mkdtemp(join(tmpdir(), "starlingdb-publish-"));
for (const pkg of dependenciesFirst(await publicPackages())) {
  const id = `${pkg.name}@${pkg.version}`;
  if (await isPublished(pkg)) {
    console.log(`npm already has ${id}`);
    continue;
  }
  const tarball = join(tarballs, `${Bun.hash(id)}.tgz`);
  await $`bun pm pack --filename ${tarball}`.cwd(pkg.dir);
  await $`npm publish ${tarball} ${dryRun}`;
}
