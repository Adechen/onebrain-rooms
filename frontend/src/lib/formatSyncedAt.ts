/** A recall sync time (RFC 3339) as a short local date and time. */
export function formatSyncedAt(at: string | null | undefined, locale: string): string {
  if (!at) return '—';
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return at;
  return date.toLocaleString(locale === 'zh-TW' ? 'zh-TW' : locale === 'zh' ? 'zh-CN' : 'en-US', {
    month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit',
  });
}
