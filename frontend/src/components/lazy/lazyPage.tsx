import React from "react";
import { useWorkspace } from "@/context/WorkspaceContext";
import { lazyWithRetry } from "@/components/lazy/lazyWithRetry";
import { LazyLoadFailed } from "@/components/lazy/LazyLoadFailed";

function WorkspaceLazyLoadFailed(
  props: Omit<React.ComponentProps<typeof LazyLoadFailed>, "t">,
) {
  const { t } = useWorkspace();
  return <LazyLoadFailed t={t} {...props} />;
}

export interface LazyPageOptions {
  /** Position of the failure message (see LazyLoadFailed's className). */
  failedClassName?: string;
}

/**
 * A page or view loaded on first use. If loading fails it says so, with
 * retry, reload and (for views with an `onClose`) close.
 */
export function lazyPage<P extends object>(
  load: () => Promise<React.ComponentType<P>>,
  { failedClassName }: LazyPageOptions = {},
): React.ComponentType<P> {
  return lazyWithRetry(load, ({ viewProps, retry }) => {
    const onClose = (viewProps as { onClose?: unknown }).onClose;
    return (
      <WorkspaceLazyLoadFailed
        retry={retry}
        className={failedClassName}
        onClose={typeof onClose === "function" ? (onClose as () => void) : undefined}
      />
    );
  });
}
