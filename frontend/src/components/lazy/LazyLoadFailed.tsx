import React from "react";

export interface LazyLoadFailedProps {
  t: (key: string) => string;
  retry: () => void;
  onClose?: () => void;
  /**
   * Where the message sits. By default it fills its place in the page; a
   * view drawn over others (the file preview) passes its own position so
   * the message, with its buttons, shows where the view would have.
   */
  className?: string;
}

/** Says a view could not load, with retry, reload and (if given) close. */
export function LazyLoadFailed({
  t,
  retry,
  onClose,
  className = "h-full min-h-[160px] w-full",
}: LazyLoadFailedProps) {
  return (
    <div
      role="alert"
      className={`flex flex-col items-center justify-center gap-3 p-6 text-center text-[13px] text-[var(--ink-secondary)] ${className}`}
    >
      <p>{t("lazyLoad.failed")}</p>
      <div className="flex flex-wrap items-center justify-center gap-2">
        <button
          type="button"
          data-lazy-action="retry"
          className="rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-3 py-1.5 text-[var(--ink)] hover:bg-[var(--surface-2)]"
          onClick={retry}
        >
          {t("lazyLoad.retry")}
        </button>
        <button
          type="button"
          data-lazy-action="reload"
          className="rounded-md border border-[var(--hairline)] px-3 py-1.5 text-[var(--ink)] hover:bg-[var(--surface-2)]"
          onClick={() => window.location.reload()}
        >
          {t("lazyLoad.reload")}
        </button>
        {onClose && (
          <button
            type="button"
            data-lazy-action="close"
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
