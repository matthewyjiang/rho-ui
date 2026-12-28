// Fails the docs build when a custom panel in the guide or in examples/ uses
// something `rho-ui.d.ts` doesn't have, with the settings an author's editor
// gets (crates/rho-ui/src/panels/editor.rs).
//
// In the guide, a `tsx` block that imports starts a file, and the blocks
// after it on the page go on with it. One that starts with `<` or `{` is
// what a component returns.
//
// Run by `npm run docs:build` after check-guide.mjs.
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const panels = mkdtempSync(join(tmpdir(), 'rho-ui-panels-'));
const types = join(panels, '.rho-ui');
const extend = '{ "extends": "../.rho-ui/tsconfig.json" }';
mkdirSync(types);
cpSync(join(root, 'crates/rho-ui/panel/rho-ui.d.ts'), join(types, 'rho-ui.d.ts'));
cpSync(join(root, 'crates/rho-ui/src/panels/tsconfig.json'), join(types, 'tsconfig.json'));

const examples = join(root, 'examples/panels');
for (const name of readdirSync(examples)) {
  if (existsSync(join(examples, name, 'view.tsx'))) cpSync(join(examples, name), join(panels, name), { recursive: true });
}

const guide = join(root, 'docs/guide');
for (const page of readdirSync(guide)) {
  const files = [];
  for (const [, code] of readFileSync(join(guide, page), 'utf8').matchAll(/^```tsx\n([\s\S]*?)^```/gm)) {
    if (/^import /m.test(code)) files.push(code);
    else if (!files.length) throw new Error(`guide/${page}: its first tsx block imports nothing`);
    else files[files.length - 1] += /^[<{]/.test(code) ? `\nvoid (() => <>\n${code}</>);\n` : `\n${code}`;
  }
  if (!files.length) continue;
  mkdirSync(join(panels, page));
  writeFileSync(join(panels, page, 'tsconfig.json'), extend);
  files.forEach((code, at) => writeFileSync(join(panels, page, `${at + 1}.tsx`), code));
}

const tsc = join(root, 'node_modules/typescript/bin/tsc');
const wrong = readdirSync(panels).filter((name) => {
  if (name === '.rho-ui') return false;
  return spawnSync(process.execPath, [tsc, '-p', name], { cwd: panels, stdio: 'inherit' }).status !== 0;
});
rmSync(panels, { recursive: true });
if (wrong.length) process.exit(1);
console.log("check-panel-examples: the guide's and the examples' panels match rho-ui.d.ts");
