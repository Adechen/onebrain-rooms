// Signs a locally built macOS app with the developer's own certificate.
//
// Without one the app only has the linker's ad-hoc signature, which macOS
// identifies by the hash of the program. Every build is then another app to
// it, and the permissions given to the last one (App Management, microphone,
// folders) no longer apply. Signed with the same certificate, every build is
// the same app.
import { spawnSync } from 'node:child_process';
import { readdirSync } from 'node:fs';
import path from 'node:path';

export const CERTIFICATE = 'OneBrain Local';
export const BUNDLE_ID = 'com.openteams.desktop';

// The signing waits while macOS asks to use the certificate's key.
const PROMPT_TIMEOUT_MS = 5 * 60 * 1000;

/** SHA-1 hashes of the certificates named `name` that `security find-identity` lists. */
export function identitiesNamed(output, name = CERTIFICATE) {
  const hashes = [...output.matchAll(/^\s*\d+\) ([0-9A-F]{40}) "(.*)"/gm)]
    .filter(match => match[2] === name)
    .map(match => match[1]);
  return [...new Set(hashes)];
}

/** What to sign, in order: the programs beside the main one, then the app around them. */
export function signingSteps(app, executables, mainExecutable) {
  return [
    ...executables
      .filter(name => name !== mainExecutable)
      .sort()
      .map(name => ({
        target: path.join(app, 'Contents', 'MacOS', name),
        identifier: `${BUNDLE_ID}.${name}`,
      })),
    { target: app, identifier: BUNDLE_ID },
  ];
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', ...options });
  if (result.error?.code === 'ETIMEDOUT') {
    throw new Error(`${command} waited too long; was the macOS prompt for the certificate answered?`);
  }
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${command} failed: ${(result.stderr || result.stdout || '').trim()}`);
  }
  return `${result.stdout}${result.stderr}`;
}

/** Signs `app`. Returns false, leaving it as it is, when this Mac has no such certificate. */
export function signLocalApp(app) {
  // Not `-v`: macOS does not list a self-signed certificate as valid.
  const identities = identitiesNamed(run('security', ['find-identity', '-p', 'codesigning']));
  if (identities.length === 0) return false;
  if (identities.length > 1) {
    // Either could be the one the permissions were given to.
    throw new Error(`More than one certificate is named "${CERTIFICATE}"; keep only the one in use.`);
  }
  const main = run('plutil', [
    '-extract', 'CFBundleExecutable', 'raw', path.join(app, 'Contents', 'Info.plist'),
  ]).trim();
  for (const { target, identifier } of signingSteps(app, readdirSync(path.join(app, 'Contents', 'MacOS')), main)) {
    run(
      'codesign',
      ['--force', '--timestamp=none', '--sign', identities[0], '--identifier', identifier, target],
      { timeout: PROMPT_TIMEOUT_MS },
    );
  }
  run('codesign', ['--verify', '--deep', '--strict', app]);
  return true;
}
