// Builds the Windows portable zip of the Slint version: the app, the `portable` marker, and a
// README. Run from anywhere:
//   node slint-app/package.mjs             →  release/Ferrite-Notes-<version>-portable-windows-<arch>.zip
//   node slint-app/package.mjs --no-build  (zip the release build that's there)

import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));

if (process.platform !== 'win32') {
  console.error('This script makes the Windows portable zip; run it on Windows.');
  process.exit(1);
}

const version = /^version = "(.+)"/m.exec(readFileSync(join(root, 'Cargo.toml'), 'utf8'))[1];
const name = `Ferrite-Notes-${version}-portable-windows-${process.arch}`;
const releaseDir = join(root, '../release');
const stage = join(releaseDir, name);
const zip = join(releaseDir, `${name}.zip`);

if (!process.argv.includes('--no-build')) {
  execFileSync('cargo', ['build', '--release', '--locked'], { cwd: root, stdio: 'inherit' });
}

rmSync(stage, { recursive: true, force: true });
rmSync(zip, { force: true });
mkdirSync(stage, { recursive: true });
copyFileSync(join(root, 'target/release/ferrite-notes.exe'), join(stage, 'ferrite-notes.exe'));
writeFileSync(join(stage, 'portable'), '');
writeFileSync(
  join(stage, 'README.txt'),
  `Ferrite Notes ${version} (portable)
================================

Unzip this folder anywhere (a USB stick, Documents, Desktop) and run
ferrite-notes.exe. Nothing is installed: your notes are saved in the
"data" folder next to the app.

The empty file named "portable" is what turns on portable mode. Keep it
next to ferrite-notes.exe.

Back up your notes
------------------
- Easiest: Settings (gear icon) > Export all notes. This writes a zip of
  plain .md text files next to the app.
- Full copy: close the app, then copy the whole "data" folder.
- The app also keeps daily backups of the last 7 days in data\\backups.

Upgrading
---------
Close the app and replace ferrite-notes.exe with the new version. Keep
the "data" folder.

Made with Slint: https://slint.dev
`.replace(/\n/g, '\r\n'),
);

// Windows' own tar writes zip files with -a; Git Bash's doesn't, so call it by its full path.
const tar = join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe');
execFileSync(tar, ['-a', '-c', '-f', zip, '-C', releaseDir, name], { stdio: 'inherit' });
rmSync(stage, { recursive: true, force: true });
console.log(`▸ ${zip} (${(statSync(zip).size / 1e6).toFixed(1)} MB)`);
