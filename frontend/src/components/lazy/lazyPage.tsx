import React from "react";
import { useWorkspace } from "@/context/WorkspaceContext";
import {
  lazyWithRetry,
  type LazyLoadFallbackProps,
} from "@/components/lazy/lazyWithRetry";

function LazyLoadFailed({
  retry,
  onClose,
}: LazyLoadFallbackProps & { onClose?: () => void }) {
  const { t } = useWorkspace();
  return (
    <div
      role="alert"
      className="flex h-full min-h-[160px] w-full flex-col items-center justify-center gap-3 p-6 text-center text-[13px] text-[var(--ink-secondary)]"
    >
      <p>{t("lazyLoad.failed")}</p>
      <div className="flex flex-wrap items-center justify-center gap-2">
        <button
          type="button"
          className="rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-3 py-1.5 text-[var(--ink)] hover:bg-[var(--surface-2)]"
          onClick={retry}
        >
          {t("lazyLoad.retry")}
        </button>
        <button
          type="button"
          className="rounded-md border border-[var(--hairline)] px-3 py-1.5 text-[var(--ink)] hover:bg-[var(--surface-2)]"
          onClick={() => window.location.reload()}
        >
          {t("lazyLoad.reload")}
        </button>
        {onClose && (
          <button
            type="button"
            className="rounded-md px-3 py-1.5 text-[var(--ink-secondary)] hover:bg-[var(--surface-2)]"
            onClick={onClose}
          >
            {t("lazyLoad.close")}
          </button>
        )}
      </div>
    </div>
  );
}

/**
 * A page or view loaded on first use. If loading fails it says so, with
 * retry, reload and (for views with an `onClose`) close.
 */
export function lazyPage<P extends object>(
  load: () => Promise<React.ComponentType<P>>,
): React.ComponentType<P> {
  return lazyWithRetry(load, ({ viewProps, ...fallbackProps }) => {
    const onClose = (viewProps as { onClose?: unknown }).onClose;
    return (
      <LazyLoadFailed
        {...fallbackProps}
        onClose={typeof onClose === "function" ? (onClose as () => void) : undefined}
      />
    );
  });
}
