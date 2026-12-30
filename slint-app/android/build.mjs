// Builds the Android app with the SDK's own tools: one small Java class and the Rust library
// need no Gradle.
//   node android/build.mjs                  →  target/android/ferrite-notes-arm64.apk
//   node android/build.mjs x86_64           (for an emulator)
//   node android/build.mjs arm64 --quick    (bigger and slower app, but rebuilds in seconds)
//   node android/build.mjs arm64 --check    (only checks that the Rust code compiles)
// Needs ANDROID_HOME, NDK_HOME and JAVA_HOME, and the Rust target. The app is signed with
// Android's debug key, so it can be installed but not published.

import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const MIN_API = 29; // Android 10: from there on, saving in Downloads needs no permission.
const TARGET_API = 35;

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..');
const windows = process.platform === 'win32';
const args = process.argv.slice(2);
const abi = args.includes('x86_64') ? 'x86_64' : 'arm64';
const target = { arm64: 'aarch64-linux-android', x86_64: 'x86_64-linux-android' }[abi];
const libs = { arm64: 'arm64-v8a', x86_64: 'x86_64' }[abi];

const need = (name) => {
  if (!process.env[name]) throw new Error(`Set ${name} first`);
  return process.env[name];
};
const [sdk, ndk, jdk] = ['ANDROID_HOME', 'NDK_HOME', 'JAVA_HOME'].map(need);
const newest = (dir, fits = () => true) =>
  readdirSync(dir).filter(fits).sort((a, b) => a.localeCompare(b, 'en', { numeric: true })).at(-1);
const tools = join(sdk, 'build-tools', newest(join(sdk, 'build-tools')));
const platform = join(sdk, 'platforms', `android-${TARGET_API}`, 'android.jar');
const llvm = join(ndk, 'toolchains/llvm/prebuilt', readdirSync(join(ndk, 'toolchains/llvm/prebuilt'))[0], 'bin');
const clang = join(llvm, `${target}${MIN_API}-clang`);

const run = (program, args, options = {}) => execFileSync(program, args, { stdio: 'inherit', cwd: root, ...options });
const java = (main, jar, args) => run(join(jdk, 'bin/java'), ['-cp', join(tools, 'lib', jar), main, ...args]);

const profile = args.includes('--quick') ? 'quick' : 'release';
console.log(`▸ Rust library (${abi}, ${profile})`);
const cmd = windows ? '.cmd' : '';
const key = target.replaceAll('-', '_');
const env = {
  ...process.env,
  ANDROID_NDK_ROOT: ndk,
  ANDROID_NDK_HOME: ndk,
  ANDROID_PLATFORM: `android-${TARGET_API}`,
  [`CC_${key}`]: clang + cmd,
  [`CXX_${key}`]: `${clang}++${cmd}`,
  [`AR_${key}`]: join(llvm, `llvm-ar${windows ? '.exe' : ''}`),
  [`CARGO_TARGET_${key.toUpperCase()}_LINKER`]: clang + cmd,
};
if (args.includes('--check')) {
  // Clippy asks for a `const` that is already there, on Android only.
  run('cargo', ['clippy', '--lib', '--locked', '--target', target, '--', '-D', 'warnings', '-A', 'clippy::missing_const_for_thread_local'], { env });
  process.exit(0);
}
// A missing function is an error here, not a crash when the app starts.
run('cargo', ['rustc', '--lib', '--crate-type', 'cdylib', '--profile', profile, '--locked', '--target', target,
  '--', '-C', 'link-arg=-Wl,--no-undefined'], { env });

console.log('▸ App');
const out = join(root, 'target/android');
const stage = join(out, abi);
rmSync(stage, { recursive: true, force: true });
mkdirSync(join(stage, 'classes'), { recursive: true });
mkdirSync(join(stage, 'lib', libs), { recursive: true });
copyFileSync(join(root, 'target', target, profile, 'libferrite_slint.so'), join(stage, 'lib', libs, 'libferrite_slint.so'));

run(join(jdk, 'bin/javac'), ['-nowarn', '-Xlint:-options', '-source', '8', '-target', '8', '-encoding', 'UTF-8', '-classpath', platform,
  '-d', join(stage, 'classes'), join(here, 'MainActivity.java')]);
java('com.android.tools.r8.D8', 'd8.jar', ['--release', '--min-api', String(MIN_API), '--lib', platform, '--output', stage,
  join(stage, 'classes/com/ferritenotes/slint/MainActivity.class')]);

// The icons are the Tauri app's.
const icons = join(root, '../src-tauri/gen/android/app/src/main/res');
const aapt = join(tools, 'aapt2');
const resources = [here, null].flatMap((own) => {
  const from = own ? join(here, 'res') : icons;
  return readdirSync(from).filter((d) => own || d.startsWith('mipmap-'))
    .flatMap((d) => readdirSync(join(from, d)).filter((f) => !f.includes('_round')).map((f) => join(from, d, f)));
});
mkdirSync(join(stage, 'res'));
run(aapt, ['compile', '-o', join(stage, 'res'), ...resources]);
const version = /^version = "(.+)"/m.exec(execFileSync('cargo', ['pkgid'], { cwd: root }).toString().replace(/.*[#@](.+)\s*$/, 'version = "$1"'))[1];
const unsigned = join(stage, 'unsigned.apk');
run(aapt, ['link', '-o', unsigned, '-I', platform, '--manifest', join(here, 'AndroidManifest.xml'),
  '--min-sdk-version', String(MIN_API), '--target-sdk-version', String(TARGET_API),
  '--version-code', '1', '--version-name', version,
  // `adb shell run-as com.ferritenotes.slint` can then open the app's own folder.
  ...(profile === 'quick' ? ['--debug-mode'] : []),
  ...readdirSync(join(stage, 'res')).map((f) => join(stage, 'res', f))]);
// The library stays uncompressed, so Android can use it straight from the app's file.
run(join(jdk, 'bin/jar'), ['--update', '--file', unsigned, '-C', stage, 'classes.dex']);
run(join(jdk, 'bin/jar'), ['--update', '--no-compress', '--file', unsigned, '-C', stage, 'lib']);

const apk = join(out, `ferrite-notes-${abi}.apk`);
run(join(tools, 'zipalign'), ['-f', '-P', '16', '4', unsigned, apk]);
// Every Android developer's machine has this key, with these well-known passwords.
const debugKey = join(homedir(), '.android/debug.keystore');
if (!existsSync(debugKey)) throw new Error(`No debug key at ${debugKey}; Android Studio makes one`);
java('com.android.apksigner.ApkSignerTool', 'apksigner.jar', ['sign', '--ks', debugKey, '--ks-pass', 'pass:android', '--key-pass', 'pass:android', apk]);
rmSync(`${apk}.idsig`, { force: true });
console.log(`▸ ${apk} (${(statSync(apk).size / 1048576).toFixed(1)} MB)`);
