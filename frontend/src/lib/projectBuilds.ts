import type { ProjectBuild } from '../../../shared/types';

/** One product path per line; blank lines are dropped. */
export const parseArtifactPaths = (text: string): string[] =>
  text
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);

export const shortCommit = (sha: string | null | undefined): string =>
  sha ? sha.slice(0, 7) : '-';

export const formatBytes = (bytes: number): string => {
  const mb = 1024 * 1024;
  return bytes >= mb
    ? `${(bytes / mb).toFixed(1)} MB`
    : `${(bytes / 1024).toFixed(1)} KB`;
};

/** How long a build ran, or has run so far. */
export const buildDuration = (
  build: Pick<ProjectBuild, 'started_at' | 'finished_at'>,
  now: number = Date.now(),
): string => {
  const start = Date.parse(build.started_at);
  const end = build.finished_at ? Date.parse(build.finished_at) : now;
  if (!Number.isFinite(start) || !Number.isFinite(end)) return '-';
  const seconds = Math.max(0, Math.round((end - start) / 1000));
  return seconds >= 60
    ? `${Math.floor(seconds / 60)}m${String(seconds % 60).padStart(2, '0')}s`
    : `${seconds}s`;
};

export const hasRunningBuild = (builds: readonly Pick<ProjectBuild, 'status'>[]) =>
  builds.some((build) => build.status === 'running');
