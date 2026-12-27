import type { MouseEvent } from 'react';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import { openExternalUrlInDesktop } from '@/lib/openExternalUrl';
import { openInSystemFileManager } from '@/lib/systemFileManager';
import {
  fileHrefToPath,
  resolveLocalPathToAbsolutePath,
} from '@/utils/readOnlyLinks';

export function isExternalMarkdownHref(href: string): boolean {
  return /^[a-zA-Z][a-zA-Z\d+.-]*:/.test(href) && !/^file:\/\//i.test(href);
}

/**
 * Preserve valid `file://` URLs that react-markdown's default URL sanitizer
 * would otherwise strip to `""`, while delegating every other URL to
 * `defaultTransform` so `javascript:` / `data:` remain blocked.
 */
export function transformMarkdownFileUrl(
  url: string,
  defaultTransform: (value: string) => string
): string {
  const trimmed = url.trim();
  if (/^file:\/\//i.test(trimmed)) {
    return fileHrefToPath(trimmed) ? trimmed : '';
  }
  return defaultTransform(url);
}

export interface MarkdownLinkClickOptions {
  onOpenFile?: (absPath: string) => void;
  /**
   * When set, non-`file://` relative links are resolved against this workspace
   * and forwarded to `onOpenFile` (used by `ChatMarkdown`).
   */
  relativeBasePath?: string | null;
}

export function handleMarkdownLinkClick(
  event: Pick<MouseEvent<HTMLAnchorElement>, 'preventDefault'>,
  resolvedHref: string,
  options: MarkdownLinkClickOptions = {}
): void {
  const { onOpenFile, relativeBasePath } = options;
  const localFilePath = fileHrefToPath(resolvedHref);
  if (localFilePath) {
    event.preventDefault();
    if (onOpenFile) {
      onOpenFile(localFilePath);
      return;
    }
    if (isLocalDesktopOrigin()) {
      void openInSystemFileManager(localFilePath);
    }
    return;
  }

  if (
    isExternalMarkdownHref(resolvedHref) &&
    openExternalUrlInDesktop(resolvedHref)
  ) {
    event.preventDefault();
    return;
  }

  if (!onOpenFile || !resolvedHref || relativeBasePath === undefined) return;

  let originalHref = resolvedHref;
  try {
    originalHref = decodeURI(resolvedHref);
  } catch {
    return;
  }

  const absPath = resolveLocalPathToAbsolutePath(
    originalHref,
    relativeBasePath
  );
  if (!absPath) return;

  event.preventDefault();
  onOpenFile(absPath);
}
