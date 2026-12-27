import { useContext, useEffect, useRef, useState, type ReactNode, type SyntheticEvent } from "react";
import { Check, Copy, X } from "lucide-react";
import { WorkspaceContext } from "@/context/WorkspaceContext";
import { i18nDict } from "@/i18n";
import { copyPlainText } from "@/lib/clipboard";

const RESULT_SHOWN_MS = 2000;

// Some Markdown is shown inside a field that opens its editor when clicked or
// on Enter; using the button must not do that.
const keepFromParents = (event: SyntheticEvent) => event.stopPropagation();

function CopyCodeButton({ getText }: { getText: () => string }) {
  // Markdown is also rendered without a workspace around it.
  const t = useContext(WorkspaceContext)?.t ?? ((key: string) => i18nDict.en[key]);
  const [result, setResult] = useState<{ ok: boolean } | null>(null);

  useEffect(() => {
    if (!result) return;
    const timer = setTimeout(() => setResult(null), RESULT_SHOWN_MS);
    return () => clearTimeout(timer);
  }, [result]);

  const Icon = result ? (result.ok ? Check : X) : Copy;
  return (
    <span className="relative m-1 shrink-0 select-none font-sans text-[12px] leading-none">
      <span
        role="status"
        className="pointer-events-none absolute right-full top-1/2 -translate-y-1/2 whitespace-nowrap rounded bg-[var(--surface-1)] text-[var(--ink-muted)]"
      >
        {result && (
          <span className="block px-1.5 py-1">
            {t(result.ok ? "filePreview.copied" : "filePreview.copyFailed")}
          </span>
        )}
      </span>
      <button
        type="button"
        className="flex h-8 w-8 items-center justify-center rounded text-[var(--ink-subtle)] transition-colors hover:bg-[var(--surface-2)] hover:text-[var(--ink)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--primary-focus)]"
        title={t("filePreview.copy")}
        aria-label={t("filePreview.copy")}
        onKeyDown={keepFromParents}
        onClick={(event) => {
          keepFromParents(event);
          void copyPlainText(getText()).then((ok) => setResult({ ok }));
        }}
      >
        <Icon size={14} aria-hidden="true" />
      </button>
    </span>
  );
}

/** A Markdown code block with a copy button beside the code, never over it. */
export function CodeBlock({ children }: { children?: ReactNode }) {
  const codeRef = useRef<HTMLPreElement>(null);
  return (
    <div className="my-2 flex max-w-full items-start rounded-md border border-[var(--hairline)] bg-[var(--surface-1)]">
      <pre
        ref={codeRef}
        className="min-w-0 flex-1 overflow-x-auto p-3 font-mono text-[0.92em] leading-relaxed text-[var(--ink-muted)] [&_code]:border-0 [&_code]:bg-transparent [&_code]:p-0 [&_code]:text-inherit"
      >
        {children}
      </pre>
      {/* Without the final line break, which would run a pasted one-line command. */}
      <CopyCodeButton getText={() => (codeRef.current?.textContent ?? "").replace(/\n$/, "")} />
    </div>
  );
}
