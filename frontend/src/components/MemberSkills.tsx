import type { BackendChatSkill, InstalledNativeSkill } from '@/types';

type Translate = (key: string, replacements?: Record<string, string | number>) => string;

/**
 * The skills a member can be given: a skill turned off for the runtime is
 * skipped by the run, so it is not offered. One already selected shows as
 * missing, so it can be cleared.
 */
export function usableSkills(items: InstalledNativeSkill[]): BackendChatSkill[] {
  return items.filter(item => item.enabled).map(item => item.skill);
}

/** Ids selected for the member that the runtime does not offer. */
export function missingSkillIds(selected: string[], installed: BackendChatSkill[]): string[] {
  const known = new Set(installed.map(skill => skill.id));
  return selected.filter(id => !known.has(id));
}

export function toggleSkillId(selected: string[], id: string): string[] {
  return selected.includes(id) ? selected.filter(item => item !== id) : [...selected, id];
}

/**
 * The installed skills one member may use, a switch each. A selected skill
 * that is gone stays listed so it can be cleared: the run refuses to start
 * while a member names a skill the runtime does not have.
 */
export function MemberSkills({ skills, loading, error, selected, disabled, onChange, t }: {
  skills: BackendChatSkill[];
  loading: boolean;
  error: string | null;
  selected: string[];
  disabled: boolean;
  onChange: (ids: string[]) => void;
  t: Translate;
}) {
  const missing = missingSkillIds(selected, skills);
  const names = selected.map(id => skills.find(skill => skill.id === id)?.name ?? id);
  return (
    <section className="ui-failover-box" aria-label={t('teamPage.skills.title')}>
      <div className="ui-failover-head"><span>{t('teamPage.skills.title')}</span></div>
      {/* Folded by default: the descriptions are long. A selected skill that is
          gone opens it, since the member cannot run until it is cleared. */}
      <details className="ui-skill-list" open={missing.length > 0}>
        <summary>
          {t('teamPage.skills.summary', { count: selected.length })}
          {names.length > 0 && <small>{names.join(', ')}</small>}
        </summary>
        <p className="ui-mcp-note">{t('teamPage.skills.desc')}</p>
        {error ? (
          <p role="alert" className="ui-mcp-error">{error}</p>
        ) : loading ? (
          <p role="status" className="ui-mcp-note">{t('teamPage.skills.loading')}</p>
        ) : skills.length === 0 ? (
          <p className="ui-mcp-note">{t('teamPage.skills.noneInstalled')}</p>
        ) : skills.map(skill => (
          <label key={skill.id} className="ui-mcp-row">
            <input
              type="checkbox"
              role="switch"
              checked={selected.includes(skill.id)}
              disabled={disabled}
              onChange={() => onChange(toggleSkillId(selected, skill.id))}
            />
            <span>
              {skill.name}
              {skill.description && <small className="ui-skill-desc" title={skill.description}>{skill.description}</small>}
            </span>
          </label>
        ))}
        {!loading && !error && missing.map(id => (
          <label key={id} className="ui-mcp-row">
            <input
              type="checkbox"
              role="switch"
              checked
              disabled={disabled}
              onChange={() => onChange(toggleSkillId(selected, id))}
            />
            <span>
              {id}
              <small>{t('teamPage.skills.missing')}</small>
            </span>
          </label>
        ))}
      </details>
    </section>
  );
}
