// `pnpm tauri ...`: the Tauri CLI, and after a build on a Mac with the
// developer's own certificate, the signing of the app (see sign-local-app.mjs).
import { spawnSync } from 'node:child_process';
import { readFileSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { CERTIFICATE, signLocalApp } from './sign-local-app.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

/** Where `tauri build` with these arguments leaves the macOS app. */
export function builtAppPath(args, productName) {
  const at = args.findIndex(arg => arg === '--target' || arg === '-t');
  const target = at >= 0 ? args[at + 1] : args.find(arg => arg.startsWith('--target='))?.slice(9);
  const profile = args.includes('--debug') || args.includes('-d') ? 'debug' : 'release';
  return path.join('src-tauri', 'target', target ?? '', profile, 'bundle', 'macos', `${productName}.app`);
}

/**
 * Tells one bundling of the app from another, since each writes its Info.plist
 * anew; null when there is no app. A build can leave an older app in place
 * (`--bundles none`, a config with another product name), and that one is not
 * this build's to sign.
 */
export function bundleStamp(app) {
  const stat = statSync(path.join(app, 'Contents', 'Info.plist'), { bigint: true, throwIfNoEntry: false });
  return stat ? `${stat.ino}:${stat.mtimeNs}` : null;
}

/** A release signs with Apple's own certificate through Tauri itself; CI has no certificate of a developer. */
export function signsLocally(args, platform, env) {
  return platform === 'darwin' && args[0] === 'build' && !args.includes('--help')
    && (!env.CI || env.CI === 'false') && !env.APPLE_SIGNING_IDENTITY && !env.APPLE_CERTIFICATE;
}

function main(args) {
  const cli = createRequire(import.meta.url).resolve('@tauri-apps/cli/tauri.js');
  const config = JSON.parse(readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
  const app = path.join(root, builtAppPath(args, config.package.productName));
  const before = bundleStamp(app);
  const result = spawnSync(process.execPath, [cli, ...args], { stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) return result.status ?? 1;
  if (!signsLocally(args, process.platform, process.env)) return 0;

  const after = bundleStamp(app);
  if (after === null || after === before) {
    console.log('This build made no macOS app to sign.');
    return 0;
  }
  try {
    console.log(
      signLocalApp(app)
        ? `Signed with "${CERTIFICATE}": ${app}`
        : `No "${CERTIFICATE}" certificate on this Mac: macOS will ask for the app's permissions again after this update.`,
    );
    return 0;
  } catch (error) {
    console.error(`The app was built but not signed. ${error.message}`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exit(main(process.argv.slice(2)));
}
