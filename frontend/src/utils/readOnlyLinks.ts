export type ReadOnlyLinkResolution = {
  href: string;
  clickable: boolean;
};

const DANGEROUS_PROTOCOL_RE = /^(javascript|vbscript|data):/i;
const HTTPS_RE = /^https:\/\//i;
const FILE_RE = /^file:\/\//i;
const WINDOWS_ABSOLUTE_PATH_RE = /^[a-zA-Z]:[\\/]/;
const URI_SCHEME_RE = /^[a-zA-Z][a-zA-Z\d+.-]*:/;

export function pathToFileHref(path: string | null | undefined): string | null {
  if (!path) return null;

  const trimmed = path.trim();
  if (!trimmed) return null;

  if (FILE_RE.test(trimmed)) {
    return trimmed;
  }

  const normalizedPath = trimmed.replace(/\\/g, '/');

  if (trimmed.startsWith('\\\\')) {
    return `file:${encodeURI(normalizedPath)}`;
  }

  if (WINDOWS_ABSOLUTE_PATH_RE.test(trimmed)) {
    return `file:///${encodeURI(normalizedPath)}`;
  }

  if (normalizedPath.startsWith('/')) {
    return `file://${encodeURI(normalizedPath)}`;
  }

  return null;
}

const ENCODED_PATH_SEPARATOR_RE = /%(?:2f|5c|00)/i;
const WINDOWS_PATH_RE = /^(?:[a-zA-Z]:[\\/]|\\\\)/;

function decodeFileUrlPathname(rawPathname: string): string | null {
  // Reject encoded path separators or NUL bytes so `%2F` / `%5C` cannot smuggle
  // ambiguous paths across POSIX and Windows.
  if (ENCODED_PATH_SEPARATOR_RE.test(rawPathname)) {
    return null;
  }

  return rawPathname
    .split('/')
    .map((segment) => {
      try {
        return decodeURIComponent(segment);
      } catch {
        return decodeURI(segment);
      }
    })
    .join('/');
}

export function fileHrefToPath(href: string | null | undefined): string | null {
  if (!href) return null;

  const trimmed = href.trim();
  if (!/^file:\/\/.+/i.test(trimmed)) return null;

  try {
    const url = new URL(trimmed);
    if (url.protocol !== 'file:') return null;

    const pathname = decodeFileUrlPathname(url.pathname);
    if (!pathname) return null;

    if (url.host && url.hostname.toLowerCase() !== 'localhost') {
      return `\\\\${url.host}${pathname.replace(/\//g, '\\')}`;
    }

    if (/^\/[a-zA-Z]:/.test(pathname)) {
      return pathname.slice(1).replace(/\//g, '\\');
    }

    return pathname;
  } catch {
    return null;
  }
}

function normalizePathForContainment(path: string): string {
  const trimmed = path.trim();
  if (WINDOWS_PATH_RE.test(trimmed)) {
    const normalized = trimmed.replace(/\\/g, '/').replace(/\/+$/, '');
    if (/^[a-zA-Z]:(?:\/|$)/.test(normalized)) {
      return `${normalized[0].toLowerCase()}${normalized.slice(1)}`;
    }
    return normalized;
  }
  // On POSIX, backslashes are literal filename characters, not separators.
  return trimmed.replace(/\/+$/, '');
}

/**
 * Returns true when `targetPath` is strictly inside `workspacePath`.
 * Rejects `..` segments and prefix collisions (e.g. `/repo-2` vs `/repo`).
 */
export function isPathWithinWorkspace(
  targetPath: string | null | undefined,
  workspacePath: string | null | undefined
): boolean {
  if (!targetPath || !workspacePath) return false;

  const target = normalizePathForContainment(targetPath);
  const root = normalizePathForContainment(workspacePath);
  if (!target || !root) return false;
  if (target.split('/').includes('..')) return false;

  return target.startsWith(`${root}/`);
}

function resolveRelativeFileHref(
  href: string,
  basePath: string | null | undefined
): string | null {
  const baseHref = pathToFileHref(basePath);
  if (!baseHref) return null;

  try {
    const resolved = new URL(
      href,
      baseHref.endsWith('/') ? baseHref : `${baseHref}/`
    );
    return resolved.protocol === 'file:' ? resolved.toString() : null;
  } catch {
    return null;
  }
}

export function resolveLocalPathToAbsolutePath(
  path: string | null | undefined,
  workspacePath: string | null | undefined
): string | null {
  if (!path) return null;

  const directHref = pathToFileHref(path);
  if (directHref) {
    return fileHrefToPath(directHref);
  }

  if (!workspacePath) return null;

  const resolvedHref = resolveRelativeFileHref(
    path.replace(/\\/g, '/'),
    workspacePath
  );
  return fileHrefToPath(resolvedHref);
}

export function resolveReadOnlyLink(
  href: string | null | undefined,
  options: {
    allowFileLinks?: boolean;
    basePath?: string | null;
  } = {}
): ReadOnlyLinkResolution | null {
  if (typeof href !== 'string') return null;

  const trimmed = href.trim();
  if (!trimmed) return null;

  if (DANGEROUS_PROTOCOL_RE.test(trimmed)) {
    return null;
  }

  if (HTTPS_RE.test(trimmed)) {
    return { href: trimmed, clickable: true };
  }

  if (options.allowFileLinks) {
    const localFileHref =
      pathToFileHref(trimmed) ??
      (trimmed.startsWith('#')
        ? null
        : resolveRelativeFileHref(trimmed, options.basePath));

    if (localFileHref) {
      return { href: localFileHref, clickable: true };
    }
  }

  if (
    trimmed.startsWith('#') ||
    trimmed.startsWith('./') ||
    trimmed.startsWith('../') ||
    trimmed.startsWith('/') ||
    !URI_SCHEME_RE.test(trimmed)
  ) {
    return { href: trimmed, clickable: false };
  }

  return null;
}
