// What a test gets the window's scripts with: a build of its own, over the modules it gives them.
//
// bun has one registry of modules for all the test files of a run. A stand-in that is put there
// (`mock.module`, a plugin), and a script that two files import, is therefore every later file's too, and
// which file is later differs from one machine to the next. load.test.ts holds the test files to this.

import { resolve } from "node:path";

const ROOT = new URL("..", import.meta.url).pathname;

/**
 * The exports of each of `files` (paths from window/defaults), which share what they import as they do in
 * the window. `modules` are given for the imports of that name, as it is written: "deckhand",
 * "../../lib/store.js".
 */
export async function load(modules: Record<string, any>, ...files: string[]): Promise<any[]> {
  const { outputs } = await Bun.build({
    entrypoints: ["all"],
    format: "cjs",
    plugins: [{
      name: "a test's own",
      setup(build) {
        build.onResolve({ filter: /^all$/ }, () => ({ path: "all", namespace: "test" }));
        build.onLoad({ filter: /.*/, namespace: "test" }, () => ({ loader: "js", contents: files.map((file, i) => `export * as _${i} from ${JSON.stringify(resolve(ROOT, file))};`).join("\n") }));
        build.onResolve({ filter: /.*/ }, ({ path }) => (Object.hasOwn(modules, path) ? { path, external: true } : undefined));
      },
    }],
  });
  const module = { exports: {} as any };
  new Function("module", "exports", "require", await outputs[0].text())(module, module.exports, (name: string) => modules[name]);
  return files.map((_, i) => module.exports[`_${i}`]);
}
