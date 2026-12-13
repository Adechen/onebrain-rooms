import React from "react";

// React.lazy keeps a failed import: once a chunk fails to load (offline on a
// phone, or an app update replaced the files), every later render throws the
// same error, and with no boundary the whole app unmounts to a blank page.
// Here a failure shows a fallback whose retry loads the chunk again.

export interface LazyLoadFallbackProps {
  error: unknown;
  /** Load the view again. */
  retry: () => void;
}

interface BoundaryProps {
  fallback: (props: LazyLoadFallbackProps) => React.ReactNode;
  onRetry: () => void;
  children: React.ReactNode;
}

interface BoundaryState {
  error: unknown;
  failed: boolean;
}

export class LazyLoadErrorBoundary extends React.Component<
  BoundaryProps,
  BoundaryState
> {
  state: BoundaryState = { error: null, failed: false };

  static getDerivedStateFromError(error: unknown): BoundaryState {
    return { error, failed: true };
  }

  componentDidCatch(error: unknown) {
    console.error("A view failed to load:", error);
  }

  private retry = () => {
    this.props.onRetry();
    this.setState({ error: null, failed: false });
  };

  render() {
    if (this.state.failed) {
      return this.props.fallback({ error: this.state.error, retry: this.retry });
    }
    return this.props.children;
  }
}

/**
 * Like React.lazy, with its own Suspense and error boundary: while loading
 * it shows nothing, and on failure `fallback` (which may retry; nothing
 * retries on its own, so an offline device does not loop).
 */
export function lazyWithRetry<P extends object>(
  load: () => Promise<React.ComponentType<P>>,
  fallback: (props: LazyLoadFallbackProps & { viewProps: P }) => React.ReactNode,
): React.ComponentType<P> {
  const makeLazy = () =>
    React.lazy(async () => ({ default: await load() }));
  let Lazy = makeLazy();
  let failedLazy: typeof Lazy | null = null;

  function LazyView(props: P) {
    const [, setAttempt] = React.useState(0);
    const Current = Lazy;
    return (
      <LazyLoadErrorBoundary
        fallback={(fallbackProps) => {
          failedLazy = Current;
          return fallback({ ...fallbackProps, viewProps: props });
        }}
        onRetry={() => {
          // A new lazy component imports again; a successful one is kept.
          if (failedLazy === Lazy) Lazy = makeLazy();
          setAttempt((attempt) => attempt + 1);
        }}
      >
        <React.Suspense fallback={null}>
          <Current {...props} />
        </React.Suspense>
      </LazyLoadErrorBoundary>
    );
  }
  return LazyView;
}
