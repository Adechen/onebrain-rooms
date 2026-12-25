import { useEffect, useMemo, useRef, useState } from 'react';
import { Folder, LayoutTemplate, MessageCircle, MessagesSquare, X } from 'lucide-react';
import { agentRuntimeApi, chatAgentsApi, chatSessionsApi, filesystemApi, sessionAgentsApi, teamPresetsApi } from '@/lib/api';
import { notifyChatInputPrefill } from '@/lib/chatInputPrefill';
import { activeTemplateMembers, defaultTemplateRunners, sameRunners } from '@/lib/templateGroup';
import type { ChatTeamPreset, TeamPresetSummary } from '../../../shared/types';
import { useWorkspace } from '@/context/WorkspaceContext';
import { AgentCharacterAvatar } from './AgentCharacterAvatar';
import { handleFor, runtimeDisplayName } from './AddAgentSheet';

type Kind = 'direct' | 'chat' | 'project' | 'template';
type Runtime = { runner: string; ready: boolean };

/**
 * Create a direct chat, a chat group or a project group in one step:
 * pick the type, tick the agents, and for a project choose its folder.
 */
export function NewGroupSheet({ onClose, onCreated, preferredRunners, initialTemplateId }: {
  onClose: () => void;
  onCreated: (sessionId: string) => void;
  preferredRunners?: string[];
  /** Open on "From template" with this template already picked. */
  initialTemplateId?: string;
}) {
  const { locale, selectedProjectId, showToast } = useWorkspace();
  const zh = (locale === 'zh' || locale === 'zh-TW');
  const [kind, setKind] = useState<Kind>(initialTemplateId ? 'template' : 'chat');
  const [runtimes, setRuntimes] = useState<Runtime[] | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [folder, setFolder] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const draftSessionId = useRef<string | null>(null);
  const [templates, setTemplates] = useState<TeamPresetSummary[] | null>(null);
  const [template, setTemplate] = useState<ChatTeamPreset | null>(null);
  const [memberRunners, setMemberRunners] = useState<Record<string, string>>({});
  const templateRequest = useRef(0);
  const [groupName, setGroupName] = useState('');
  const tw = locale === 'zh-TW';
  const say = (traditional: string, simplified: string, english: string) => (zh ? (tw ? traditional : simplified) : english);

  useEffect(() => {
    agentRuntimeApi.list()
      .then(result => {
        const found = result.runners
          .filter(status => status.installed)
          .map(status => ({ runner: status.runner_type, ready: status.executable }));
        setRuntimes(found);
        setSelected(found.filter(item => item.ready && (!preferredRunners || preferredRunners.includes(item.runner))).map(item => item.runner));
      })
      .catch(() => setRuntimes([]));
  }, [preferredRunners]);

  const ready = useMemo(() => (runtimes ?? []).filter(item => item.ready), [runtimes]);

  useEffect(() => {
    if (kind !== 'template' || templates !== null) return;
    teamPresetsApi.list(locale)
      .then(result => setTemplates(result.teams.filter(team => team.enabled && team.member_count > 0)))
      .catch(error => {
        setTemplates([]);
        showToast(error instanceof Error ? error.message : String(error));
      });
  }, [kind, locale, templates, showToast]);

  const pickTemplate = async (id: string) => {
    // Only the last template clicked wins, however the answers come back.
    const request = ++templateRequest.current;
    try {
      const detail = await teamPresetsApi.get(id, locale);
      if (request !== templateRequest.current) return;
      setTemplate(detail);
      setGroupName(detail.name);
      setMemberRunners({});
    } catch (error) {
      if (request !== templateRequest.current) return;
      showToast(error instanceof Error ? error.message : String(error));
    }
  };

  useEffect(() => {
    if (initialTemplateId) void pickTemplate(initialTemplateId);
    // Only the template the sheet was opened with.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialTemplateId]);

  // Give every member an AI once both the template and the installed AIs are
  // known, whichever arrives last; choices already made are kept.
  useEffect(() => {
    if (!template || runtimes === null) return;
    setMemberRunners(current => {
      const next = defaultTemplateRunners(template.members, runtimes, current);
      return sameRunners(current, next) ? current : next;
    });
  }, [template, runtimes]);

  const templateMemberList = template ? activeTemplateMembers(template.members) : [];

  const choose = (next: Kind) => {
    setKind(next);
    if (next === 'direct') {
      setSelected(current => current.length ? current.slice(0, 1) : ready.slice(0, 1).map(item => item.runner));
    }
  };

  const toggle = (runner: string) => {
    if (kind === 'direct') {
      setSelected([runner]);
      return;
    }
    setSelected(current => current.includes(runner) ? current.filter(item => item !== runner) : [...current, runner]);
  };

  const pickFolder = async () => {
    try {
      const result = await filesystemApi.selectDirectory({});
      if (!result.cancelled && result.path) setFolder(result.path);
    } catch (error) {
      showToast(error instanceof Error ? error.message : String(error));
    }
  };

  const title = (() => {
    const names = selected.map(runtimeDisplayName);
    if (kind === 'direct') return names[0] ?? (zh ? (locale === 'zh-TW' ? '單聊' : '单聊') : 'Direct chat');
    if (kind === 'project' && folder) return folder.split('/').filter(Boolean).pop() ?? folder;
    return names.slice(0, 3).join(zh ? '、' : ', ') + (names.length > 3 ? (zh ? ' 等' : ' and more') : '');
  })();

  const templateMembers = templateMemberList.filter(member => memberRunners[member.id]);
  const canCreate = !busy && (kind === 'template'
    ? templateMembers.length > 0
    : selected.length > 0 && (kind !== 'project' || folder !== null));

  const createFromTemplate = async () => {
    if (!template) return;
    setBusy(true);
    try {
      const created = await chatSessionsApi.createFromTemplate({
        template_id: template.id,
        locale,
        project_id: selectedProjectId || null,
        workspace_path: folder,
        title: groupName.trim() || null,
        members: templateMembers.map(member => ({
          member_id: member.id,
          runner_type: memberRunners[member.id],
          // The server keeps the template's model while the AI is unchanged.
          model_name: null,
        })),
      });
      // Stored before the chat opens, so its message box picks it up once.
      if (created.starter_prompt) {
        notifyChatInputPrefill({ sessionId: created.session.id, text: created.starter_prompt, mode: 'free' });
      }
      onCreated(created.session.id);
      onClose();
    } catch (error) {
      showToast(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  };

  const create = async () => {
    if (!canCreate) return;
    if (kind === 'template') {
      await createFromTemplate();
      return;
    }
    setBusy(true);
    try {
      const sessionId = draftSessionId.current ?? (await chatSessionsApi.create({
        title,
        workspace_path: kind === 'project' ? folder : null,
        // Only the agents ticked here join, not the project's default members.
        project_id: selectedProjectId || null,
        skip_default_members: true,
      })).id;
      draftSessionId.current = sessionId;
      const agents = await chatAgentsApi.list();
      for (const runner of selected) {
        const agent = agents.find(candidate => candidate.runner_type === runner && candidate.owner_project_id === null && !candidate.owner_session_id) ?? await chatAgentsApi.create({
          name: handleFor(runner),
          runner_type: runner,
          system_prompt: null,
          tools_enabled: null,
          model_name: null,
        });
        await sessionAgentsApi.add(sessionId, { agent_id: agent.id, workspace_path: null, allowed_skill_ids: null });
      }
      onCreated(sessionId);
      onClose();
    } catch (error) {
      showToast(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  };

  const kinds: Array<{ id: Kind; label: string; hint: string; Icon: typeof MessageCircle }> = [
    { id: 'direct', label: zh ? (locale === 'zh-TW' ? '單聊' : '单聊') : 'Direct', hint: zh ? (locale === 'zh-TW' ? '和一個 Agent 一對一' : '和一个 Agent 一对一') : 'One agent', Icon: MessageCircle },
    { id: 'chat', label: zh ? '聊天群' : 'Chat group', hint: zh ? (locale === 'zh-TW' ? '討論、研究、寫作' : '讨论、调研、写作') : 'Discuss and research', Icon: MessagesSquare },
    { id: 'project', label: zh ? (locale === 'zh-TW' ? '專案群' : '项目群') : 'Project group', hint: zh ? (locale === 'zh-TW' ? '在一個資料夾裡寫程式碼' : '在一个文件夹里写代码') : 'Code in a folder', Icon: Folder },
    { id: 'template', label: say('從範本', '从模板', 'From template'), hint: say('角色和流程都設定好', '角色和流程都设好', 'Roles and steps set up'), Icon: LayoutTemplate },
  ];

  const runnerOptions = (runtimes ?? []).filter(runtime => runtime.ready);

  return (
    <div className="ui-sheet-backdrop" role="dialog" aria-modal="true" aria-label={zh ? '新建' : 'New chat'} onClick={busy ? undefined : onClose}>
      <div className="ui-sheet" onClick={event => event.stopPropagation()}>
        <div className="ui-sheet-head">
          <strong>{zh ? '新建' : 'New chat'}</strong>
          <button type="button" className="ui-sheet-close" disabled={busy} onClick={onClose} aria-label={zh ? (locale === 'zh-TW' ? '關閉' : '关闭') : 'Close'}><X size={18} /></button>
        </div>

        <div className="ui-kind-row" role="radiogroup">
          {kinds.map(({ id, label, hint, Icon }) => (
            <button key={id} type="button" role="radio" aria-checked={kind === id} className="ui-kind" disabled={busy || !!draftSessionId.current} onClick={() => choose(id)}>
              <Icon size={18} /><strong>{label}</strong><small>{hint}</small>
            </button>
          ))}
        </div>

        {kind === 'template' ? (
          <>
            <p className="ui-sheet-label">{say('選範本', '选模板', 'Choose a template')}</p>
            {templates === null ? (
              <p className="ui-sheet-hint">{say('正在載入範本……', '正在加载模板……', 'Loading templates…')}</p>
            ) : (
              <div className="ui-template-list" role="radiogroup" aria-label={say('範本', '模板', 'Templates')}>
                {templates.map(team => (
                  <button key={team.id} type="button" role="radio" aria-checked={template?.id === team.id} className="ui-template" disabled={busy} onClick={() => void pickTemplate(team.id)}>
                    <strong>{team.name}</strong>
                    <small>{team.description}</small>
                    <small className="ui-template-count">{say(`${team.member_count} 位成員`, `${team.member_count} 位成员`, `${team.member_count} members`)}</small>
                  </button>
                ))}
              </div>
            )}

            {template && (
              <>
                <p className="ui-sheet-label">{say('成員與使用的 AI', '成员与使用的 AI', 'Members and their AI')}</p>
                {runnerOptions.length === 0 ? (
                  <p className="ui-sheet-hint">{say('沒有可用的 AI。先在終端機安裝並登入 Claude Code、Codex 或 Gemini CLI。', '没有可用的 AI。先在终端安装并登录 Claude Code、Codex 或 Gemini CLI。', 'No AI is ready. Install and sign in to Claude Code, Codex or Gemini CLI first.')}</p>
                ) : (
                  <ul className="ui-template-members">
                    {templateMemberList.map(member => (
                      <li key={member.id}>
                        <span>
                          <strong>@{member.name}</strong>
                          {member.id === template.lead_member_id && <small>{say('主持', '主持', 'Lead')}</small>}
                        </span>
                        <select
                          aria-label={say(`${member.name} 使用的 AI`, `${member.name} 使用的 AI`, `AI for ${member.name}`)}
                          value={memberRunners[member.id] ?? ''}
                          disabled={busy}
                          onChange={event => setMemberRunners(current => ({ ...current, [member.id]: event.target.value }))}
                        >
                          {runnerOptions.map(runtime => (
                            <option key={runtime.runner} value={runtime.runner}>
                              {runtimeDisplayName(runtime.runner)}{runtime.runner === member.runner_type ? say('（建議）', '（推荐）', ' (suggested)') : ''}
                            </option>
                          ))}
                        </select>
                      </li>
                    ))}
                  </ul>
                )}
                {template.workflow_steps.length > 0 && (
                  <p className="ui-sheet-label">{say('流程', '流程', 'Steps')}</p>
                )}
                {template.workflow_steps.length > 0 && (
                  <ol className="ui-template-steps">
                    {template.workflow_steps.map(step => <li key={step.title}>{step.title}</li>)}
                  </ol>
                )}

                <p className="ui-sheet-label">{say('群名稱', '群名称', 'Group name')}</p>
                <input className="ui-template-name" value={groupName} disabled={busy} onChange={event => setGroupName(event.target.value)} />

                <p className="ui-sheet-label">{say('資料夾（選填）', '文件夹（选填）', 'Folder (optional)')}</p>
                <div className="ui-folder-row">
                  <button type="button" className="ui-folder" disabled={busy} onClick={() => void pickFolder()}>
                    <Folder size={16} />{folder ?? say('選擇資料夾…', '选择文件夹…', 'Choose a folder…')}
                  </button>
                  {folder && (
                    <button type="button" className="ui-folder-clear" disabled={busy} aria-label={say('不指定資料夾', '不指定文件夹', 'No folder')} onClick={() => setFolder(null)}>
                      <X size={14} />
                    </button>
                  )}
                </div>
              </>
            )}
          </>
        ) : (<>
        <p className="ui-sheet-label">{kind === 'direct' ? (zh ? (locale === 'zh-TW' ? '選一個成員' : '选一个成员') : 'Choose one agent') : (zh ? (locale === 'zh-TW' ? '選成員' : '选成员') : 'Choose agents')}</p>
        {runtimes === null ? (
          <p className="ui-sheet-hint">{zh ? (locale === 'zh-TW' ? '正在查詢已安裝的 Agent……' : '正在查找已安装的 Agent……') : 'Looking for installed agents…'}</p>
        ) : runtimes.length === 0 ? (
          <p className="ui-sheet-hint">
            {zh ? (locale === 'zh-TW' ? '沒有找到程式設計 Agent。先在終端機安裝並登入 Claude Code、Codex 或 Gemini CLI。' : '没有找到编程 Agent。先在终端安装并登录 Claude Code、Codex 或 Gemini CLI。') : 'No coding agents found. Install and sign in to Claude Code, Codex or Gemini CLI first.'}
          </p>
        ) : (
          <div className="ui-pick-grid">
            {runtimes.map(({ runner, ready: runnable }) => (
              <button key={runner} type="button" className="ui-pick" aria-pressed={selected.includes(runner)} disabled={!runnable || busy || !!draftSessionId.current} onClick={() => toggle(runner)}>
                <span className="paper-person-avatar"><AgentCharacterAvatar identity={runner}>{runtimeDisplayName(runner)[0]}</AgentCharacterAvatar></span>
                <span>{runtimeDisplayName(runner)}</span>
                {!runnable && <small>{zh ? (locale === 'zh-TW' ? '需要登入' : '需要登录') : 'Sign in first'}</small>}
              </button>
            ))}
          </div>
        )}

        </>)}

        {kind === 'project' && (
          <>
            <p className="ui-sheet-label">{zh ? (locale === 'zh-TW' ? '專案資料夾' : '项目文件夹') : 'Project folder'}</p>
            <button type="button" className="ui-folder" disabled={busy || !!draftSessionId.current} onClick={() => void pickFolder()}>
              <Folder size={16} />{folder ?? (zh ? (locale === 'zh-TW' ? '選擇資料夾…' : '选择文件夹…') : 'Choose a folder…')}
            </button>
          </>
        )}

        <button type="button" className="ui-sheet-primary" disabled={!canCreate} onClick={() => void create()}>
          {busy ? '…' : kind === 'template' ? say('用範本建群', '用模板建群', 'Create from template') : kind === 'direct' ? (zh ? (locale === 'zh-TW' ? '開始聊天' : '开始聊天') : 'Start chat') : (zh ? '建群' : 'Create group')}
        </button>
      </div>
    </div>
  );
}
