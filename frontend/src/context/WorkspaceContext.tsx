import { resolveUserMessageMentions } from "@/lib/userMessageRouting";
import { failedSendOutcome } from "@/lib/failedSend";
import { setChatClearedAt } from './workspace/chatScreenClear';
import { NeedsAckError } from '@/lib/chatQueueApi';
import { createSameTickRequests } from '@/lib/sameTickRequests';
import { sessionsToList } from '@/lib/projectSessions';
import { applyOrder } from '@/lib/useListReorder';
import { mostRecentlyActiveProjectId } from '@/lib/recentProject';
import { useDispatchAcknowledgements } from './workspace/useWorkspaceChatRuntime';
import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from 'react';
import {
  BackendChatSession,
  JsonValue,
  Member,
  MemberQueueSnapshot,
  Message,
  Provider,
  WorkflowSessionStatusResponse,
} from '@/types';
import { i18nDict } from '@/i18n';
import { mockFrontendApi } from '@/lib/mockFrontendApi';
import type { WorkspaceBootstrapMock } from '@/mockApiData';
import {
  chatAgentsApi,
  chatMessagesApi,
  chatQueuesApi,
  chatRuntimeApi,
  chatSessionsApi,
  cliConfigApi,
  inboxApi,
  projectApi,
  sessionAgentsApi,
  skillsApi,
  systemApi,
  workflowApi,
} from '@/lib/api';
import {
  type CreateProjectRequest,
  type InboxItem,
  type Project,
} from '../../../shared/types';
import {
  effectiveSessionAgentModelName,
  mapMessages,
  mapProviders,
  mapSessionAgentsToMembers,
  mapSessions,
} from '@/lib/mappers';
import { isTransientRequestError } from '@/lib/batchedRequests';
import {
  missingReferenceIds,
  rememberReferencedMessages,
  resolveMessageReferences,
} from '@/lib/messageReferences';
import {
  MAX_EMPTY_PAGES_IN_A_ROW,
  createPagingGenerations,
  earlierPageStillApplies,
  MESSAGE_PAGE_SIZE,
  mergeLatestPage,
  mergeSincePage,
  prependEarlierPage,
  readBackMovedOn,
} from '@/lib/messagePages';
import {
  beginLoad,
  fail,
  failKeepingData,
  initialAsync,
  succeed,
} from '@/lib/asyncResource';
import { createLatestRequest, createOrderedAnswers } from '@/lib/latestRequest';
import {
  hasRunningWorkflowActivity,
  isWorkflowSidebarRunning,
} from '@/lib/workflowSidebarState';
import {
  EXECUTOR_APPROVAL_CHANGED_EVENT,
  type ExecutorApprovalChangedDetail,
} from '@/lib/executorApprovalEvents';
import { useWorkspaceState } from './workspace/useWorkspaceState';
import { useWorkspaceChatRuntime } from './workspace/useWorkspaceChatRuntime';
import type {
  LoadMessageResult,
  WorkspaceContextProps,
} from './workspace/workspaceContextContract';
import type { ChatStreamEvent } from './workspace/workspaceChatStreamTypes';
export type { WorkspaceContextProps } from './workspace/workspaceContextContract';
import {
  DEFAULT_CHAT_INPUT_MODE,
  chatSessionUpdatePayload,
  resolveChatInputMode,
  type SendMessageOptions,
} from './workspace/workspaceContextTypes';
export * from './workspace/workspaceContextTypes';
import {
  EMPTY_INBOX_SUMMARY,
  INBOX_LIGHT_REFRESH_DELAY_MS,
  INBOX_LIST_LIMIT,
  INBOX_REFRESH_INTERVAL_MS,
  SIDEBAR_RUNNING_INDICATOR_POLL_MS,
  chatMessageFontSizeFromConfig,
  countUnreadInboxItems,
  createClientMessageId,
  decrementInboxSummaryEntries,
  extractAgentMentions,
  filterInboxItemsForEnabledSources,
  filterInboxSummaryForEnabledSources,
  filterMessagesForSession,
  filterQueuedUserMessagesFromSnapshot,
  hasRunningSessionAgent,
  inboxCountValue,
  inboxNotificationSettingsSignature,
  isAutoReadableInboxItem,
  isOptimisticUserMessage,
  loadSessionRunningIndicators,
  localeFromConfig,
  playInboxNotificationSound,
  queuedUserMessagesByIdFromSnapshot,
  resolveProjectMainAgentId,
  resolveProjectMainAgentName,
  setActiveNotificationSessionId,
  showInboxSystemNotification,
  themePreferenceFromConfig,
  userMessageClientId,
  withSessionIdsBySession,
} from './workspace/workspaceContextUtils';
import {
  deliveryCardToMessage,
  deliveryCardsForSession,
  mergePersistedWithDeliveryCards,
} from './workspace/chatDeliveryRuntime';

export type { ChatStreamEvent } from './workspace/workspaceChatStreamTypes';
export * from './workspace/workspaceContextUtils';

const isExecutorApprovalInboxItem = (item: InboxItem): boolean =>
  item.kind === 'executor_approval' ||
  item.source_type === 'executor_approval';

const PENDING_APPROVAL_INBOX_LIMIT = 100;

export const WorkspaceContext = createContext<WorkspaceContextProps | undefined>(
  undefined,
);

export const WorkspaceProvider: React.FC<{ children: React.ReactNode }> = ({
  children,
}) => {
  const workspaceState = useWorkspaceState();
  const {
    themePreference,
    paperScheme,
    setThemePreferenceState,
    systemTheme,
    setSystemTheme,
    locale,
    setLocaleState,
    chatMessageFontSize,
    setChatMessageFontSizeState,
    activeSessionId,
    setActiveSessionId,
    sessionsAsync,
    setSessionsAsync,
    archivedSessionsAsync,
    setArchivedSessionsAsync,
    projectsAsync,
    setProjectsAsync,
    selectedProjectId,
    setSelectedProjectIdState,
    allMessages,
    setAllMessages,
    memberQueuesBySessionAgentId,
    setMemberQueuesBySessionAgentId,
    chatDeliveryRuntime,
    dispatchChatDeliverySync,
    chatDeliveryRuntimeRef,
    workflowRuntimeLinesByExecution,
    setWorkflowRuntimeLinesByExecution,
    messagesAsync,
    setMessagesAsync,
    membersAsync,
    setMembersAsync,
    mainAgentName,
    setMainAgentName,
    providersAsync,
    setProvidersAsync,
    skillsAsync,
    setSkillsAsync,
    configAsync,
    setConfigAsync,
    environment,
    setEnvironment,
    inboxSummaryAsync,
    setInboxSummaryAsync,
    inboxItemsAsync,
    setInboxItemsAsync,
    pendingApprovalSessionIds,
    setPendingApprovalSessionIds,
    pendingApprovalSessionIdsRef,
    waitingApprovalSessionIds,
    setWaitingApprovalSessionIds,
    waitingApprovalSessionIdsRef,
    workflowCardAsync,
    setWorkflowCardAsync,
    workspaceChangesAsync,
    setWorkspaceChangesAsync,
    chatInputModeBySessionId,
    setChatInputModeBySessionId,
    strategies,
    setStrategies,
    mockAgentRepliesByMention,
    setMockAgentRepliesByMention,
    selectedStrategyId,
    setSelectedStrategyId,
    selectedOnboardType,
    setSelectedOnboardType,
    smartRouting,
    setSmartRouting,
    showCost,
    setShowCost,
    showExplanation,
    setShowExplanation,
    warnOverDollar,
    setWarnOverDollar,
    weeklyCost,
    setWeeklyCost,
    weeklySaved,
    setWeeklySaved,
    earlyBirdLeft,
    setEarlyBirdLeft,
    activeSettingsTab,
    setActiveSettingsTab,
    isAddMemberModalOpen,
    setIsAddMemberModalOpen,
    isAddProviderModalOpen,
    setIsAddProviderModalOpen,
    toast,
    setToast,
    runActivityStore,
    theme,
    mockBootstrapRef,
    toastDurationMsRef,
    allMessagesRef,
    latestConfigRef,
    configPatchQueueRef,
    publishVisibleConfig,
    ensureConfigPatchQueue,
    saveConfigPatch,
    messagesRequestIdRef,
    queueRequestIdRef,
    inboxRequestIdRef,
    inboxLightRefreshTimerRef,
    inboxSoundProjectIdRef,
    inboxSoundSettingsSignatureRef,
    inboxSoundPrimedRef,
    inboxUnreadSoundIdsRef,
    inboxAutoReadProjectIdRef,
    inboxInitialUnreadItemIdsRef,
    autoMarkedInboxItemIdsRef,
    workspaceChangesRequestIdRef,
    initialRefreshStartedRef,
    initialRefreshCompletedRef,
    sessionRunningIndicatorRequestsRef,
    sessionWorkflowStatusRequestsRef,
    activeSessionIdRef,
    selectedProjectIdRef,
    activeWorkspacePathRef,
    sessionLeadAgentIdBySessionIdRef,
    workflowRouteAgentIdRef,
    agentNamesByIdRef,
    agentModelsByIdRef,
    notifiedTokenUsageSignaturesRef,
    optimisticallyStoppedSessionAgentIdsRef,
    runningAgentSessionIdsRef,
    unreadAgentCompletionSessionIdsRef,
    acknowledgedWorkflowInputIdsRef,
    acknowledgedWorkflowErrorSessionIdsRef,
    persistAgentSessionActivityStorage,
    persistWorkflowInputAcknowledgementStorage,
    persistWorkflowErrorAcknowledgementStorage,
    syncSessionAgentActivityIndicator,
    acknowledgeWorkflowInput,
    syncSessionWorkflowInputIndicator,
    acknowledgeWorkflowError,
    syncSessionWorkflowErrorIndicator,
    clearUnreadAgentCompletion,
    clearPendingWorkflowInput,
    clearWorkflowErrorAttention,
    chatInputMode,
    showToast,
    persistUiPreference,
    setTheme,
    setLocale,
    setChatMessageFontSize,
    makeListSetter,
    setSessions,
    setMembers,
    setProviders,
    setSessionRunningIndicator,
    applyChatRuntimeSnapshot,
    setSessionWorkflowRunningIndicator,
    setSessionWorkflowStatusIndicators,
    clearSessionScopedState,
    setSelectedProjectId,
    syncSessionLeadAgent,
    ensureWorkflowRouteToMainAgent,
    setSessionChatInputMode,
    setChatInputMode,
  } = workspaceState;

  const applyMockBootstrap = useCallback(
    (bootstrap: WorkspaceBootstrapMock) => {
      const messagesBySession = withSessionIdsBySession(
        bootstrap.messagesBySession,
      );
      mockBootstrapRef.current = { ...bootstrap, messagesBySession };
      toastDurationMsRef.current = bootstrap.defaults.toastDurationMs;
      setSessionsAsync(initialAsync([]));
      setArchivedSessionsAsync(initialAsync([]));
      setAllMessages(messagesBySession);
      clearSessionScopedState();
      setMembersAsync(initialAsync(bootstrap.members));
      setProvidersAsync(initialAsync(bootstrap.providers));
      setStrategies(bootstrap.strategies);
      setMockAgentRepliesByMention(bootstrap.agentRepliesByMention);
      setSelectedStrategyId(bootstrap.defaults.selectedStrategyId);
      setSelectedOnboardType(bootstrap.defaults.selectedOnboardType);
      setSmartRouting(bootstrap.defaults.smartRouting);
      setShowCost(bootstrap.defaults.showCost);
      setShowExplanation(bootstrap.defaults.showExplanation);
      setWarnOverDollar(bootstrap.defaults.warnOverDollar);
      setWeeklyCost(bootstrap.defaults.weeklyCost);
      setWeeklySaved(bootstrap.defaults.weeklySaved);
      setEarlyBirdLeft(bootstrap.defaults.earlyBirdLeft);
      setActiveSettingsTab(bootstrap.defaults.activeSettingsTab);
    },
    [clearSessionScopedState],
  );

  const refreshProjects = useCallback(async (): Promise<void> => {
    setProjectsAsync(beginLoad);
    try {
      const projects = await projectApi.listProjects();
      setProjectsAsync(succeed(projects));
      const currentProjectId = selectedProjectIdRef.current;
      if (
        projects.length > 0 &&
        !projects.some((project) => project.id === currentProjectId)
      ) {
        // The remembered project is gone, or was never stored for this
        // address (the desktop app gets a new port each launch): open the
        // project last chatted in rather than the newest one.
        const ids = projects.map((project) => project.id);
        let nextId = ids[0];
        if (ids.length > 1) {
          const lists = await Promise.all(
            ids.map((id) => projectApi.listSessions(id).catch(() => [])),
          );
          nextId =
            mostRecentlyActiveProjectId(
              ids,
              Object.fromEntries(ids.map((id, i) => [id, lists[i]])),
            ) ?? nextId;
        }
        // The user may have picked or created a project while the chats loaded.
        if (selectedProjectIdRef.current === currentProjectId) {
          setSelectedProjectId(nextId);
        }
      } else if (projects.length === 0 && currentProjectId) {
        setSelectedProjectId('');
      }
    } catch (err) {
      setProjectsAsync((prev) => fail(prev, err, []));
    }
  }, [setSelectedProjectId]);

  const createProject = useCallback(
    async (data: CreateProjectRequest): Promise<Project> => {
      const project = await projectApi.createProject(data);
      setProjectsAsync((prev) =>
        succeed([
          project,
          ...prev.data.filter((item) => item.id !== project.id),
        ]),
      );
      setSelectedProjectId(project.id);
      return project;
    },
    [setSelectedProjectId],
  );

  const syncActiveSessionSelection = useCallback(
    (activeBackendSessions: BackendChatSession[]): string => {
      const currentActiveSessionId = activeSessionIdRef.current;
      const nextActiveSessionId = activeBackendSessions.some(
        (session) => session.id === currentActiveSessionId,
      )
        ? currentActiveSessionId
        : (activeBackendSessions[0]?.id ?? '');

      if (nextActiveSessionId !== currentActiveSessionId) {
        activeSessionIdRef.current = nextActiveSessionId;
        setActiveSessionId(nextActiveSessionId);
      }

      if (!nextActiveSessionId) {
        clearSessionScopedState();
      }

      return nextActiveSessionId;
    },
    [clearSessionScopedState],
  );

  const sessionAnswersRef = useRef(createOrderedAnswers());
  const refreshSessions = useCallback(async (): Promise<void> => {
    const projectId = selectedProjectIdRef.current;
    const answer = sessionAnswersRef.current.begin();
    setSessionsAsync(beginLoad);
    try {
      const backend = sessionsToList(await chatSessionsApi.list('active'), projectId);
      if (selectedProjectIdRef.current !== projectId) return;
      const ignoredSessionAgentIds = new Set(
        optimisticallyStoppedSessionAgentIdsRef.current,
      );
      const currentActiveSessionId = activeSessionIdRef.current;
      const nextActiveSessionId = backend.some(
        (session) => session.id === currentActiveSessionId,
      )
        ? currentActiveSessionId
        : (backend[0]?.id ?? '');
      const runningIndicators = await loadSessionRunningIndicators(
        backend.map((session) => session.id),
        ignoredSessionAgentIds,
      );
      if (selectedProjectIdRef.current !== projectId || answer.isStale()) return;
      answer.applied();

      sessionLeadAgentIdBySessionIdRef.current = {
        ...sessionLeadAgentIdBySessionIdRef.current,
        ...Object.fromEntries(
          backend.map((session) => [session.id, session.lead_agent_id]),
        ),
      };
      setChatInputModeBySessionId((prev) => ({
        ...prev,
        ...Object.fromEntries(
          backend.map((session) => [
            session.id,
            resolveChatInputMode(session.chat_input_mode),
          ]),
        ),
      }));

      const activeBackendSessions = backend;
      syncActiveSessionSelection(activeBackendSessions);
      const nextWaitingApprovalSessionIds = new Set<string>();
      for (const [sid, ind] of runningIndicators) {
        if (ind.hasPendingApproval) nextWaitingApprovalSessionIds.add(sid);
      }
      waitingApprovalSessionIdsRef.current = nextWaitingApprovalSessionIds;
      setWaitingApprovalSessionIds(nextWaitingApprovalSessionIds);
      const mapped = mapSessions(backend, nextActiveSessionId).map(
        (session) => {
          const indicators = runningIndicators.get(session.id);
          const hasRunningAgent = indicators?.hasRunningAgent ?? false;
          const workflowSidebarState =
            indicators?.workflowSidebarState ?? 'idle';
          const pendingWorkflowInputId =
            indicators?.pendingWorkflowInputId ?? null;
          const pendingWorkflowReviewId =
            indicators?.pendingWorkflowReviewId ?? null;
          const hasWorkflowError = syncSessionWorkflowErrorIndicator(
            session.id,
            workflowSidebarState,
          );
          return {
            ...session,
            hasRunningAgent,
            hasRunningWorkflow: isWorkflowSidebarRunning(workflowSidebarState),
            workflowSidebarState,
            pendingWorkflowInputId,
            hasPendingWorkflowInput: syncSessionWorkflowInputIndicator(
              session.id,
              pendingWorkflowInputId,
            ),
            pendingWorkflowReviewId,
            hasPendingWorkflowReview: Boolean(pendingWorkflowReviewId),
            hasWorkflowError,
            hasUnreadAgentCompletion: syncSessionAgentActivityIndicator(
              session.id,
              hasRunningAgent,
            ),
            hasPendingApproval:
              pendingApprovalSessionIdsRef.current.has(session.id) ||
              nextWaitingApprovalSessionIds.has(session.id),
          };
        },
      );
      setSessionsAsync(succeed(mapped));
    } catch (err) {
      if (answer.isStale()) return;
      setSessionsAsync((prev) => fail(prev, err));
    }
  }, [
    syncActiveSessionSelection,
    syncSessionAgentActivityIndicator,
    syncSessionWorkflowErrorIndicator,
    syncSessionWorkflowInputIndicator,
  ]);

  const refreshArchivedSessions = useCallback(async (): Promise<void> => {
    const projectId = selectedProjectIdRef.current;
    setArchivedSessionsAsync(beginLoad);
    try {
      const backend = sessionsToList(await chatSessionsApi.list('archived'), projectId);
      if (selectedProjectIdRef.current !== projectId) return;
      setArchivedSessionsAsync(succeed(mapSessions(backend, null)));
    } catch (err) {
      setArchivedSessionsAsync((prev) => fail(prev, err));
    }
  }, []);

  const refreshInbox = useCallback(async (): Promise<void> => {
    const projectId = selectedProjectIdRef.current;
    const requestId = inboxRequestIdRef.current + 1;
    inboxRequestIdRef.current = requestId;

    if (!projectId) {
      inboxSoundProjectIdRef.current = null;
      inboxSoundSettingsSignatureRef.current =
        inboxNotificationSettingsSignature(configAsync.data);
      inboxSoundPrimedRef.current = false;
      inboxUnreadSoundIdsRef.current = new Set();
      inboxAutoReadProjectIdRef.current = null;
      inboxInitialUnreadItemIdsRef.current = new Set();
      setInboxSummaryAsync(succeed(EMPTY_INBOX_SUMMARY));
      setInboxItemsAsync(succeed([]));
      pendingApprovalSessionIdsRef.current = new Set();
      setPendingApprovalSessionIds(new Set());
      waitingApprovalSessionIdsRef.current = new Set();
      setWaitingApprovalSessionIds(new Set());
      return;
    }
    const settingsSignature = inboxNotificationSettingsSignature(
      configAsync.data,
    );
    if (inboxSoundProjectIdRef.current !== projectId) {
      inboxSoundProjectIdRef.current = projectId;
      inboxSoundPrimedRef.current = false;
      inboxUnreadSoundIdsRef.current = new Set();
    }
    if (inboxSoundSettingsSignatureRef.current !== settingsSignature) {
      inboxSoundSettingsSignatureRef.current = settingsSignature;
      inboxSoundPrimedRef.current = false;
      inboxUnreadSoundIdsRef.current = new Set();
    }

    setInboxSummaryAsync(beginLoad);
    setInboxItemsAsync(beginLoad);
    try {
      const [summary, itemsResponse, approvalItemsResponse] =
        await Promise.all([
          inboxApi.getSummary({ project_id: projectId, session_id: null }),
          inboxApi.listItems({
            project_id: projectId,
            session_id: null,
            unread: true,
            archived: false,
            limit: INBOX_LIST_LIMIT,
          }),
          inboxApi.listItems({
            project_id: projectId,
            session_id: null,
            unread: false,
            archived: false,
            limit: PENDING_APPROVAL_INBOX_LIMIT,
          }),
        ]);
      if (
        inboxRequestIdRef.current !== requestId ||
        selectedProjectIdRef.current !== projectId
      ) {
        return;
      }
      const visibleSummary = filterInboxSummaryForEnabledSources(
        configAsync.data,
        summary,
      );
      const visibleItems = filterInboxItemsForEnabledSources(
        configAsync.data,
        itemsResponse.items,
      );
      if (inboxAutoReadProjectIdRef.current !== projectId) {
        inboxAutoReadProjectIdRef.current = projectId;
        inboxInitialUnreadItemIdsRef.current = new Set(
          visibleItems.map((item) => item.id),
        );
      }
      const unreadItemIds = new Set(visibleItems.map((item) => item.id));
      const newUnreadItems = visibleItems.filter(
        (item) => !inboxUnreadSoundIdsRef.current.has(item.id),
      );
      if (inboxSoundPrimedRef.current) {
        showInboxSystemNotification(configAsync.data, newUnreadItems);
        playInboxNotificationSound(configAsync.data, newUnreadItems);
      }
      inboxUnreadSoundIdsRef.current = unreadItemIds;
      inboxSoundPrimedRef.current = true;
      setInboxSummaryAsync(succeed(visibleSummary));
      setInboxItemsAsync(succeed(visibleItems));
      const nextPendingApprovalSessionIds = new Set(
        approvalItemsResponse.items
          .filter(
            (item) =>
              isExecutorApprovalInboxItem(item) && item.session_id,
          )
          .map((item) => item.session_id as string),
      );
      const prevPendingApprovalSessionIds =
        pendingApprovalSessionIdsRef.current;
      if (
        nextPendingApprovalSessionIds.size !==
          prevPendingApprovalSessionIds.size ||
        [...nextPendingApprovalSessionIds].some(
          (id) => !prevPendingApprovalSessionIds.has(id),
        )
      ) {
        pendingApprovalSessionIdsRef.current = nextPendingApprovalSessionIds;
        setPendingApprovalSessionIds(nextPendingApprovalSessionIds);
      }
    } catch (err) {
      if (inboxRequestIdRef.current !== requestId) return;
      setInboxSummaryAsync((prev) => fail(prev, err));
      setInboxItemsAsync((prev) => fail(prev, err));
    }
  }, [configAsync.data]);

  const scheduleInboxRefresh = useCallback(() => {
    if (inboxLightRefreshTimerRef.current) return;
    inboxLightRefreshTimerRef.current = setTimeout(() => {
      inboxLightRefreshTimerRef.current = null;
      void refreshInbox();
    }, INBOX_LIGHT_REFRESH_DELAY_MS);
  }, [refreshInbox]);

  const decrementInboxSummaryForItems = useCallback((items: InboxItem[]) => {
    const removed = countUnreadInboxItems(items);
    if (removed.total === 0) return;
    setInboxSummaryAsync((prev) => {
      const nextUnreadCount =
        inboxCountValue(prev.data.unread_count) - BigInt(removed.total);
      return succeed({
        ...prev.data,
        unread_count: nextUnreadCount > 0n ? nextUnreadCount : 0n,
        unread_by_kind: decrementInboxSummaryEntries(
          prev.data.unread_by_kind,
          removed.byKind,
        ),
        unread_by_severity: decrementInboxSummaryEntries(
          prev.data.unread_by_severity,
          removed.bySeverity,
        ),
      });
    });
  }, []);

  const removeInboxItemsFromList = useCallback(
    (itemIds: string[]) => {
      if (itemIds.length === 0) return;
      const ids = new Set(itemIds);
      const removedItems = inboxItemsAsync.data.filter((item) =>
        ids.has(item.id),
      );
      setInboxItemsAsync((prev) => {
        const nextItems = prev.data.filter((item) => !ids.has(item.id));
        return nextItems.length === prev.data.length ? prev : succeed(nextItems);
      });
      decrementInboxSummaryForItems(removedItems);
    },
    [decrementInboxSummaryForItems, inboxItemsAsync.data],
  );

  const markInboxItemRead = useCallback(
    async (itemId: string): Promise<void> => {
      if (!itemId) return;
      await inboxApi.markRead(itemId);
      removeInboxItemsFromList([itemId]);
      scheduleInboxRefresh();
    },
    [removeInboxItemsFromList, scheduleInboxRefresh],
  );

  const markInboxItemsRead = useCallback(
    async (itemIds: string[]): Promise<void> => {
      const ids = Array.from(new Set(itemIds.filter(Boolean)));
      if (ids.length === 0) return;
      await inboxApi.markManyRead({ ids });
      removeInboxItemsFromList(ids);
      scheduleInboxRefresh();
    },
    [removeInboxItemsFromList, scheduleInboxRefresh],
  );

  const markAllInboxRead = useCallback(async (): Promise<void> => {
    const projectId = selectedProjectIdRef.current;
    await inboxApi.markAllRead({
      project_id: projectId || null,
      session_id: null,
    });
    setInboxItemsAsync(succeed([]));
    setInboxSummaryAsync(succeed(EMPTY_INBOX_SUMMARY));
    scheduleInboxRefresh();
  }, [scheduleInboxRefresh]);

  const archiveInboxItem = useCallback(
    async (itemId: string): Promise<void> => {
      if (!itemId) return;
      await inboxApi.archive(itemId);
      removeInboxItemsFromList([itemId]);
      scheduleInboxRefresh();
    },
    [removeInboxItemsFromList, scheduleInboxRefresh],
  );

  useEffect(() => {
    setActiveNotificationSessionId(activeSessionId);
  }, [activeSessionId]);

  useEffect(() => {
    if (!activeSessionId) return;
    const ids = inboxItemsAsync.data
      .filter(
        (item) =>
          item.session_id === activeSessionId &&
          item.read_at === null &&
          item.archived_at === null &&
          isAutoReadableInboxItem(item) &&
          !inboxInitialUnreadItemIdsRef.current.has(item.id) &&
          !autoMarkedInboxItemIdsRef.current.has(item.id),
      )
      .map((item) => item.id);
    if (ids.length === 0) return;

    for (const id of ids) {
      autoMarkedInboxItemIdsRef.current.add(id);
    }
    void markInboxItemsRead(ids).catch(() => {
      for (const id of ids) {
        autoMarkedInboxItemIdsRef.current.delete(id);
      }
    });
  }, [activeSessionId, inboxItemsAsync.data, markInboxItemsRead]);

  useEffect(() => {
    void refreshInbox();
    if (!selectedProjectId) return undefined;
    const intervalId = setInterval(() => {
      void refreshInbox();
    }, INBOX_REFRESH_INTERVAL_MS);
    return () => clearInterval(intervalId);
  }, [refreshInbox, selectedProjectId]);

  useEffect(
    () => () => {
      if (inboxLightRefreshTimerRef.current) {
        clearTimeout(inboxLightRefreshTimerRef.current);
      }
    },
    [],
  );

  useEffect(() => {
    if (sessionsAsync.source !== 'api') return;
    const current = sessionsAsync.data;
    const hasApproval = (id: string) =>
      pendingApprovalSessionIds.has(id) ||
      waitingApprovalSessionIds.has(id);
    const needsPatch = current.some(
      (session) => session.hasPendingApproval !== hasApproval(session.id),
    );
    if (!needsPatch) return;
    setSessionsAsync(
      succeed(
        current.map((session) => ({
          ...session,
          hasPendingApproval: hasApproval(session.id),
        })),
      ),
    );
  }, [
    pendingApprovalSessionIds,
    waitingApprovalSessionIds,
    sessionsAsync,
    setSessionsAsync,
  ]);

  const refreshSessionLists = useCallback(async (): Promise<void> => {
    await Promise.all([refreshSessions(), refreshArchivedSessions()]);
  }, [refreshArchivedSessions, refreshSessions]);

  const renameSession = useCallback(
    async (sessionId: string, title: string): Promise<void> => {
      const nextTitle = title.trim();
      if (!nextTitle) return;
      try {
        await chatSessionsApi.update(
          sessionId,
          chatSessionUpdatePayload({ title: nextTitle }),
        );
        await refreshSessionLists();
      } catch (err) {
        showToast(
          err instanceof Error
            ? `Rename failed: ${err.message}`
            : 'Rename failed.',
          'error',
        );
        throw err;
      }
    },
    [refreshSessionLists],
  );

  const archiveSession = useCallback(
    async (sessionId: string): Promise<void> => {
      try {
        await chatSessionsApi.archive(sessionId);
        await refreshSessionLists();
      } catch (err) {
        showToast(
          err instanceof Error
            ? `Archive failed: ${err.message}`
            : 'Archive failed.',
          'error',
        );
        throw err;
      }
    },
    [refreshSessionLists],
  );

  const reorderQueueRef = useRef<Promise<void>>(Promise.resolve());
  const reorderSessions = useCallback(
    (sessionIds: string[], manual: boolean): Promise<void> => {
      if (manual) {
        // A refresh already under way still has the old order.
        sessionAnswersRef.current.invalidate();
        setSessionsAsync((prev) => ({ ...prev, data: applyOrder(prev.data, sessionIds) }));
      }
      // One at a time, so the last order made is the one that is kept.
      const save = reorderQueueRef.current.then(() =>
        chatSessionsApi.reorder(sessionIds, manual),
      );
      const settled = save.catch(() => undefined).then(async () => {
        // Not between two saves: the list would jump back for a moment.
        if (reorderQueueRef.current === settled) await refreshSessions();
      });
      reorderQueueRef.current = settled;
      return save;
    },
    [refreshSessions, setSessionsAsync],
  );

  const pinSession = useCallback(
    async (sessionId: string, pinned: boolean): Promise<void> => {
      try {
        if (pinned) {
          await chatSessionsApi.pin(sessionId);
        } else {
          await chatSessionsApi.unpin(sessionId);
        }
        await refreshSessionLists();
      } catch (err) {
        showToast(
          err instanceof Error
            ? `Pin update failed: ${err.message}`
            : 'Pin update failed.',
          'error',
        );
        throw err;
      }
    },
    [refreshSessionLists],
  );

  const deleteSession = useCallback(
    async (sessionId: string): Promise<void> => {
      try {
        await chatSessionsApi.delete(sessionId);
        await refreshSessionLists();
      } catch (err) {
        showToast(
          err instanceof Error
            ? `Delete failed: ${err.message}`
            : 'Delete failed.',
          'error',
        );
        throw err;
      }
    },
    [refreshSessionLists],
  );

  const restoreSession = useCallback(
    async (sessionId: string): Promise<void> => {
      try {
        await chatSessionsApi.restore(sessionId);
        await refreshSessionLists();
      } catch (err) {
        showToast(
          err instanceof Error
            ? `Restore failed: ${err.message}`
            : 'Restore failed.',
          'error',
        );
        throw err;
      }
    },
    [refreshSessionLists],
  );

  // refreshMessages and refreshMembers start together when a chat opens and
  // ask for the same three lists; requests of the same tick share one fetch.
  const shareSameTickRef = useRef(createSameTickRequests());
  const listAgentsShared = useCallback(
    (projectId: string | null | undefined) =>
      shareSameTickRef.current(`agents:${projectId ?? ''}`, () =>
        chatAgentsApi.list(projectId ? { projectId } : undefined),
      ),
    [],
  );
  const listSessionAgentsShared = useCallback(
    (sessionId: string) =>
      shareSameTickRef.current(`session-agents:${sessionId}`, () =>
        sessionAgentsApi.list(sessionId),
      ),
    [],
  );
  const listProjectMembersShared = useCallback(
    (projectId: string) =>
      shareSameTickRef.current(`project-members:${projectId}`, () =>
        projectApi.listMembers(projectId),
      ),
    [],
  );

  // Per chat: whether older messages exist and where reading back continues
  // (a long chat loads its latest page first and reads back on demand), and
  // a generation that clearing the history bumps, so answers to requests
  // made before it are dropped.
  const messagesPagingRef = useRef<
    Record<string, { hasMore: boolean; before: string | null }>
  >({});
  const pagingGenerationsRef = useRef(createPagingGenerations());
  const [messagesHasMoreBySession, setMessagesHasMoreBySession] = useState<
    Record<string, boolean>
  >({});
  const setSessionPaging = useCallback(
    (sid: string, paging: { hasMore: boolean; before: string | null }) => {
      messagesPagingRef.current = { ...messagesPagingRef.current, [sid]: paging };
      setMessagesHasMoreBySession((prev) =>
        prev[sid] === paging.hasMore ? prev : { ...prev, [sid]: paging.hasMore },
      );
    },
    [],
  );
  // Leaving a chat makes answers to its pending page requests stale, so
  // coming back (A, B, then A) never applies one from the earlier visit.
  useEffect(() => {
    const sid = activeSessionId;
    return () => {
      if (sid) pagingGenerationsRef.current.invalidate(sid);
    };
  }, [activeSessionId]);
  const loadedPaging = (sid: string) =>
    messagesPagingRef.current[sid] ?? { hasMore: false, before: null };

  const refreshMessages = useCallback(async (): Promise<void> => {
    const sid = activeSessionIdRef.current;
    const requestId = messagesRequestIdRef.current + 1;
    messagesRequestIdRef.current = requestId;
    const shouldUpdateActiveMessages = () =>
      messagesRequestIdRef.current === requestId &&
      activeSessionIdRef.current === sid;

    if (!sid) {
      if (shouldUpdateActiveMessages()) {
        setMessagesAsync(succeed([]));
      }
      return;
    }

    setMessagesAsync(beginLoad);
    // A history cleared meanwhile makes this answer stale.
    const generation = pagingGenerationsRef.current.current(sid);
    try {
      const projectId = selectedProjectIdRef.current;
      const requestedAt = Date.now();
      const [
        backendPage,
        backendAgents,
        sessionAgents,
        projectMembers,
        runtimeSnapshot,
      ] =
        await Promise.all([
          chatMessagesApi.page(sid, { limit: MESSAGE_PAGE_SIZE }),
          listAgentsShared(projectId).catch(() => []),
          listSessionAgentsShared(sid).catch(() => []),
          projectId ? listProjectMembersShared(projectId).catch(() => []) : [],
          chatRuntimeApi.getSnapshot(sid).catch(() => null),
        ]);
      // A failed runtime fetch must preserve the current run projection
      // instead of fabricating an empty snapshot that wipes active runs.
      if (runtimeSnapshot) {
        applyChatRuntimeSnapshot(runtimeSnapshot, { requestedAt });
      } else {
        dispatchChatDeliverySync({
          type: 'snapshot_failed',
          sessionId: sid,
          receivedAt: Date.now(),
        });
      }
      const projectMemberNameByAgentId = new Map(
        projectMembers
          .filter((member) => member.agent_id && member.member_name?.trim())
          .map((member) => [
            member.agent_id as string,
            member.member_name as string,
          ]),
      );
      const sessionAgentByAgentId = new Map(
        sessionAgents.map((sessionAgent) => [
          sessionAgent.agent_id,
          sessionAgent,
        ]),
      );
      const agentNamesById: Record<string, string> = {};
      const agentModelsById: Record<string, string | null> = {};
      for (const a of backendAgents) {
        agentNamesById[a.id] = projectMemberNameByAgentId.get(a.id) ?? a.name;
        agentModelsById[a.id] = effectiveSessionAgentModelName(
          a,
          sessionAgentByAgentId.get(a.id),
        );
      }
      agentNamesByIdRef.current = agentNamesById;
      agentModelsByIdRef.current = agentModelsById;
      const mapped = mapMessages(backendPage.messages, {
        agentNamesById,
        agentModelsById,
      });
      if (pagingGenerationsRef.current.current(sid) !== generation) return;
      setAllMessages((prev) => {
        const current = filterMessagesForSession(sid, prev[sid] ?? []);
        // Persisted messages are the truth. Keep only optimistic user
        // messages the backend has not persisted yet; in-flight agent state
        // comes from delivery cards at render time, not from allMessages.
        const persistedClientIds = new Set(
          mapped
            .map(userMessageClientId)
            .filter((id): id is string => Boolean(id)),
        );
        const carried = current.filter((message) => {
          if (message.isAgentRunning || !isOptimisticUserMessage(message)) {
            return false;
          }
          const clientId = userMessageClientId(message);
          return clientId !== undefined && !persistedClientIds.has(clientId);
        });
        // The latest page; earlier messages read back before are kept.
        const merged = mergeLatestPage(
          {
            messages: current.filter(
              (message) =>
                !message.isAgentRunning && !isOptimisticUserMessage(message),
            ),
            ...loadedPaging(sid),
          },
          {
            messages: mapped,
            hasMore: backendPage.has_more,
            before: backendPage.next_before,
          },
        );
        setSessionPaging(sid, { hasMore: merged.hasMore, before: merged.before });
        const next = resolveMessageReferences([...merged.messages, ...carried]);
        if (shouldUpdateActiveMessages()) {
          setMessagesAsync(
            succeed(
              filterQueuedUserMessagesFromSnapshot(
                next,
                runtimeSnapshot?.queues ?? [],
                sid,
              ),
            ),
          );
        }
        return { ...prev, [sid]: next };
      });
    } catch (err) {
      const mock = mockBootstrapRef.current?.messagesBySession[sid] ?? [];
      setAllMessages((prev) =>
        mock.length > 0 && !prev[sid] ? { ...prev, [sid]: mock } : prev,
      );
      if (shouldUpdateActiveMessages()) {
        setMessagesAsync((prev) => fail(prev, err, mock));
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    applyChatRuntimeSnapshot,
    dispatchChatDeliverySync,
    listAgentsShared,
    listProjectMembersShared,
    listSessionAgentsShared,
    setSessionPaging,
  ]);

  const mapPagedMessages = useCallback(
    (backend: Parameters<typeof mapMessages>[0]) =>
      mapMessages(backend, {
        agentNamesById: agentNamesByIdRef.current,
        agentModelsById: agentModelsByIdRef.current,
      }),
    [],
  );

  // Reading back: the page before where reading back stopped. Pages holding
  // only hidden messages are passed over (a few in a row); it stops when the
  // backend no longer moves on. Resolves to whether new messages were added.
  const loadingEarlierRef = useRef(new Set<string>());
  const loadEarlierMessages = useCallback(async (): Promise<boolean> => {
    const sid = activeSessionIdRef.current;
    if (!sid || loadingEarlierRef.current.has(sid)) return false;
    loadingEarlierRef.current.add(sid);
    const generation = pagingGenerationsRef.current.current(sid);
    try {
      for (let pages = 0; pages < MAX_EMPTY_PAGES_IN_A_ROW; pages += 1) {
        const paging = loadedPaging(sid);
        if (!paging.hasMore || !paging.before) return false;
        const page = await chatMessagesApi.page(sid, {
          limit: MESSAGE_PAGE_SIZE,
          before: paging.before,
        });
        // Cleared meanwhile, or the reader went to another chat.
        if (
          !pagingGenerationsRef.current.isCurrent(sid, generation, activeSessionIdRef.current)
        ) {
          return false;
        }
        // A jump or refresh moved where reading back continues meanwhile:
        // this answer is out of date.
        if (!earlierPageStillApplies(paging.before, loadedPaging(sid))) return false;
        const pageLoaded = {
          messages: mapPagedMessages(page.messages),
          hasMore: page.has_more,
          before: page.next_before,
        };
        if (!readBackMovedOn(paging.before, pageLoaded)) {
          setSessionPaging(sid, { hasMore: false, before: paging.before });
          return false;
        }
        setSessionPaging(sid, { hasMore: pageLoaded.hasMore, before: pageLoaded.before });
        const loadedIds = new Set(
          (allMessagesRef.current[sid] ?? []).map((message) => message.id),
        );
        // Only messages not loaded yet count (and are revealed).
        if (pageLoaded.messages.some((message) => !loadedIds.has(message.id))) {
          setAllMessages((prev) => {
            const current = filterMessagesForSession(sid, prev[sid] ?? []);
            const merged = prependEarlierPage(
              { messages: current, ...paging },
              pageLoaded,
            );
            return { ...prev, [sid]: resolveMessageReferences(merged.messages) };
          });
          return true;
        }
      }
      return false;
    } catch {
      return false;
    } finally {
      loadingEarlierRef.current.delete(sid);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mapPagedMessages, setAllMessages, setSessionPaging]);

  // Jumping to a message that is not loaded: read it and everything after
  // it. Resolves to the message once loaded, or why not.
  const loadMessagesSince = useCallback(
    async (messageId: string): Promise<LoadMessageResult> => {
      const sid = activeSessionIdRef.current;
      if (!sid) return { status: 'cancelled' };
      const loaded = (allMessagesRef.current[sid] ?? []).find(
        (message) => message.id === messageId,
      );
      if (loaded) return { status: 'loaded', message: loaded };
      const generation = pagingGenerationsRef.current.current(sid);
      let page: Awaited<ReturnType<typeof chatMessagesApi.page>>;
      try {
        page = await chatMessagesApi.page(sid, { since: messageId });
      } catch (error) {
        // A clear or a chat switch during the request makes its failure moot.
        if (
          !pagingGenerationsRef.current.isCurrent(sid, generation, activeSessionIdRef.current)
        ) {
          return { status: 'cancelled' };
        }
        // The backend answers 400 for a message that is not in this chat.
        return (error as { status?: number } | null)?.status === 400
          ? { status: 'not-found' }
          : { status: 'failed' };
      }
      if (
        !pagingGenerationsRef.current.isCurrent(sid, generation, activeSessionIdRef.current)
      ) {
        return { status: 'cancelled' };
      }
      const mapped = mapPagedMessages(page.messages);
      const pageLoaded = {
        messages: mapped,
        hasMore: page.has_more,
        before: page.next_before,
      };
      setAllMessages((prev) => {
        const current = filterMessagesForSession(sid, prev[sid] ?? []);
        const merged = mergeSincePage(
          { messages: current, ...loadedPaging(sid) },
          pageLoaded,
        );
        setSessionPaging(sid, { hasMore: merged.hasMore, before: merged.before });
        return { ...prev, [sid]: resolveMessageReferences(merged.messages) };
      });
      const message = mapped.find((candidate) => candidate.id === messageId);
      // Read but hidden from the list (a system notice): nothing to show.
      return message ? { status: 'loaded', message } : { status: 'not-found' };
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [allMessagesRef, mapPagedMessages, setAllMessages, setSessionPaging],
  );

  const clearSessionHistory = useCallback(
    async (sessionId: string): Promise<void> => {
      // Answers to page requests made before the clear must not bring the
      // cleared messages back.
      // If the clear fails, where reading back continues stays as it was.
      try {
        pagingGenerationsRef.current.invalidate(sessionId);
        await chatSessionsApi.clearHistory(sessionId);
        pagingGenerationsRef.current.invalidate(sessionId);
        setSessionPaging(sessionId, { hasMore: false, before: null });
        // Nothing is left to hide, so a stale clear point would only confuse.
        setChatClearedAt(sessionId, null);
        if (activeSessionIdRef.current === sessionId) {
          await refreshMessages();
        } else {
          setAllMessages((prev) => ({ ...prev, [sessionId]: [] }));
        }
      } catch (err) {
        showToast(
          err instanceof Error
            ? `Clear failed: ${err.message}`
            : 'Clear failed.',
          'error',
        );
        throw err;
      }
    },
    [refreshMessages, setAllMessages, setSessionPaging],
  );

  // Mark a session agent as stop-requested without removing its visible
  // delivery card. The card should switch directly to the backend's
  // persisted "Agent stopped" message, avoiding an empty gap while the stop
  // request propagates.
  const markSessionAgentStopped = useCallback((sessionAgentId: string) => {
    if (!sessionAgentId) return;
    optimisticallyStoppedSessionAgentIdsRef.current.add(sessionAgentId);
    const sid = activeSessionIdRef.current;
    if (!sid) return;
    const hasRemainingRunningAgent = deliveryCardsForSession(
      chatDeliveryRuntimeRef.current,
      sid,
    ).some((delivery) => delivery.sessionAgentId !== sessionAgentId);
    setSessionRunningIndicator(sid, hasRemainingRunningAgent);
  }, [setSessionRunningIndicator]);

  const mergeMemberQueueSnapshot = useCallback(
    (queue: MemberQueueSnapshot) => {
      setMemberQueuesBySessionAgentId((prev) => ({
        ...prev,
        [queue.session_agent_id]: queue,
      }));
    },
    [],
  );

  const refreshMemberQueues = useCallback(async (): Promise<void> => {
    const sid = activeSessionIdRef.current;
    const requestId = queueRequestIdRef.current + 1;
    queueRequestIdRef.current = requestId;

    if (!sid) {
      setMemberQueuesBySessionAgentId({});
      return;
    }

    try {
      const response = await chatQueuesApi.listSession(sid);
      if (
        queueRequestIdRef.current !== requestId ||
        activeSessionIdRef.current !== sid
      ) {
        return;
      }
      setMemberQueuesBySessionAgentId((prev) => {
        const next = { ...prev };
        for (const [sessionAgentId, queue] of Object.entries(next)) {
          if (queue.session_id === sid) {
            delete next[sessionAgentId];
          }
        }
        for (const queue of response.members) {
          next[queue.session_agent_id] = queue;
        }
        return next;
      });
    } catch {
      // Queue state is auxiliary UI; message/member refresh remains authoritative.
    }
  }, []);

  const deleteQueuedMessage = useCallback(
    async (sessionId: string, queueId: string): Promise<void> => {
      const response = await chatQueuesApi.deleteQueued(sessionId, queueId);
      mergeMemberQueueSnapshot(response.queue);
      // When the backend also removed the underlying chat_messages row, drop the matching
      // message from the visible conversation so it disappears without a manual refresh.
      const deletedMessageId = response.deleted_chat_message_id;
      if (deletedMessageId) {
        setAllMessages((prev) => {
          const current = filterMessagesForSession(
            sessionId,
            prev[sessionId] ?? [],
          );
          const updated = current.filter(
            (message) => message.id !== deletedMessageId,
          );
          if (updated.length === current.length) return prev;
          const next = { ...prev, [sessionId]: updated };
          setMessagesAsync(succeed(updated));
          return next;
        });
      }
    },
    [mergeMemberQueueSnapshot],
  );

  const membersRequestRef = useRef(
    createLatestRequest(() => activeSessionIdRef.current),
  );
  /** The chat whose members `membersAsync` holds. */
  const membersSidRef = useRef<string | null>(null);
  const membersAsyncRef = useRef(membersAsync);
  membersAsyncRef.current = membersAsync;

  const continueMemberQueue = useCallback(
    async (sessionId: string, sessionAgentId: string): Promise<void> => {
      const response = await chatQueuesApi.continueMember(
        sessionId,
        sessionAgentId,
      );
      mergeMemberQueueSnapshot(response.queue);
    },
    [mergeMemberQueueSnapshot],
  );

  const refreshMembers = useCallback(async (): Promise<void> => {
    const sid = activeSessionIdRef.current;
    // Only the newest request for the chat still open may apply its result:
    // switching chats (or refreshing again) makes older answers stale.
    const current = membersRequestRef.current.begin(sid);
    const stale = () => !current();
    if (!sid) {
      membersSidRef.current = null;
      setMembersAsync(succeed([]));
      setMainAgentName(null);
      return;
    }

    if (membersSidRef.current !== sid) {
      // Another chat's members must not show while this chat's load.
      membersSidRef.current = sid;
      setMembersAsync(beginLoad(initialAsync<Member[]>([])));
    } else {
      setMembersAsync(beginLoad);
    }
    try {
      const projectId = selectedProjectIdRef.current;
      const ignoredSessionAgentIds = new Set(
        optimisticallyStoppedSessionAgentIdsRef.current,
      );
      const [agents, sessionAgents, projectMembers] = await Promise.all([
        listAgentsShared(projectId),
        // A failure here is an error, not a chat without members.
        listSessionAgentsShared(sid),
        projectId ? listProjectMembersShared(projectId).catch(() => []) : [],
      ]);
      if (stale()) return;
      setSessionRunningIndicator(
        sid,
        hasRunningSessionAgent(sessionAgents, ignoredSessionAgentIds),
      );
      const mainAgentId = resolveProjectMainAgentId(projectMembers);
      const mainAgentName = resolveProjectMainAgentName(projectMembers, agents);
      const hasMainAgentInSession =
        !!mainAgentId &&
        sessionAgents.some((sessionAgent) => sessionAgent.agent_id === mainAgentId);
      workflowRouteAgentIdRef.current = hasMainAgentInSession
        ? mainAgentId
        : null;
      setMainAgentName(mainAgentName);
      if (mainAgentId && hasMainAgentInSession) {
        void syncSessionLeadAgent(sid, mainAgentId);
      }
      const projectMemberNameByAgentId = new Map(
        projectMembers
          .filter((member) => member.agent_id && member.member_name?.trim())
          .map((member) => [
            member.agent_id as string,
            member.member_name as string,
          ]),
      );
      agentNamesByIdRef.current = Object.fromEntries(
        agents.map((agent) => [
          agent.id,
          projectMemberNameByAgentId.get(agent.id) ?? agent.name,
        ]),
      );
      const sessionAgentByAgentId = new Map(
        sessionAgents.map((sessionAgent) => [
          sessionAgent.agent_id,
          sessionAgent,
        ]),
      );
      agentModelsByIdRef.current = Object.fromEntries(
        agents.map((agent) => [
          agent.id,
          effectiveSessionAgentModelName(
            agent,
            sessionAgentByAgentId.get(agent.id),
          ),
        ]),
      );
      const mapped = mapSessionAgentsToMembers(
        sessionAgents,
        agents,
        projectMembers,
      );
      setMembersAsync(succeed(mapped));
    } catch (err) {
      if (stale()) return;
      // A failed refresh keeps this chat's members already shown (still as
      // the server's, with the error); only a chat with none loaded yet
      // falls back to the local placeholder.
      if (membersAsyncRef.current.source === 'api') {
        setMembersAsync((prev) => failKeepingData(prev, err));
        return;
      }
      workflowRouteAgentIdRef.current = null;
      setMainAgentName(mockBootstrapRef.current?.members[0]?.name ?? null);
      setMembersAsync((prev) =>
        fail(prev, err, mockBootstrapRef.current?.members ?? []),
      );
    }
  }, [
    listAgentsShared,
    listProjectMembersShared,
    listSessionAgentsShared,
    setSessionRunningIndicator,
    syncSessionLeadAgent,
  ]);

  const refreshProviders = useCallback(async (): Promise<void> => {
    setProvidersAsync(beginLoad);
    try {
      const [infos, cliConfig] = await Promise.all([
        cliConfigApi.listProviders(),
        cliConfigApi.getConfig().catch(() => null),
      ]);
      const mapped = mapProviders(infos, cliConfig);
      setProvidersAsync(succeed(mapped));
    } catch (err) {
      setProvidersAsync((prev) =>
        fail(prev, err, mockBootstrapRef.current?.providers ?? []),
      );
    }
  }, []);

  const refreshSkills = useCallback(async (): Promise<void> => {
    setSkillsAsync(beginLoad);
    try {
      const list = await skillsApi.list();
      setSkillsAsync(succeed(list));
    } catch (err) {
      setSkillsAsync((prev) => fail(prev, err, []));
    }
  }, []);

  const refreshConfig = useCallback(async (): Promise<void> => {
    setConfigAsync(beginLoad);
    try {
      const info = await systemApi.getInfo();
      setEnvironment(info.environment);
      ensureConfigPatchQueue(info.config);
    } catch (err) {
      setConfigAsync((prev) => fail(prev, err, null));
    }
  }, [ensureConfigPatchQueue]);

  useEffect(() => {
    const config = configAsync.data;
    if (!config) return;
    latestConfigRef.current = config;
    setThemePreferenceState(themePreferenceFromConfig(config.theme));
    setLocaleState(localeFromConfig(config.language));
    setChatMessageFontSizeState(
      chatMessageFontSizeFromConfig(config.chat_bubble_font_size),
    );
  }, [configAsync.data]);

  const refreshWorkflowCard = useCallback(
    async (messageId: string): Promise<void> => {
      setWorkflowCardAsync(beginLoad);
      try {
        const card = await chatMessagesApi.getWorkflowCard(messageId, 'full');
        setWorkflowCardAsync(succeed(card));
      } catch (err) {
        setWorkflowCardAsync((prev) => fail(prev, err, null));
      }
    },
    [],
  );

  const loadSessionWorkflowStatus = useCallback(
    async (
      sessionId: string,
    ): Promise<WorkflowSessionStatusResponse | null> => {
      if (!sessionId) return null;
      const existing =
        sessionWorkflowStatusRequestsRef.current.get(sessionId);
      if (existing) return existing;

      const request = workflowApi
        .getSessionStatus(sessionId)
        .catch(() => null)
        .finally(() => {
          if (
            sessionWorkflowStatusRequestsRef.current.get(sessionId) === request
          ) {
            sessionWorkflowStatusRequestsRef.current.delete(sessionId);
          }
        });
      sessionWorkflowStatusRequestsRef.current.set(sessionId, request);
      return request;
    },
    [],
  );

  const refreshSessionWorkflowStatus = useCallback(
    async (sessionId: string): Promise<void> => {
      const status = await loadSessionWorkflowStatus(sessionId);
      if (status) {
        setSessionWorkflowStatusIndicators(sessionId, status);
      }
    },
    [loadSessionWorkflowStatus, setSessionWorkflowStatusIndicators],
  );

  const refreshSessionRunningIndicators = useCallback(
    async (sessionId: string): Promise<void> => {
      if (!sessionId) return;
      const existing = sessionRunningIndicatorRequestsRef.current.get(sessionId);
      if (existing) return existing;

      const request = (async () => {
        const ignoredSessionAgentIds = new Set(
          optimisticallyStoppedSessionAgentIdsRef.current,
        );
        const [sessionAgents, workflowStatus] = await Promise.all([
          sessionAgentsApi.list(sessionId).catch(() => null),
          loadSessionWorkflowStatus(sessionId),
        ]);

        if (sessionAgents) {
          setSessionRunningIndicator(
            sessionId,
            hasRunningSessionAgent(sessionAgents, ignoredSessionAgentIds),
          );
          const hasWaitingApproval = sessionAgents.some(
            (sa) =>
              !ignoredSessionAgentIds.has(sa.id) &&
              sa.state === 'waitingapproval',
          );
          const prev = waitingApprovalSessionIdsRef.current;
          const wasWaiting = prev.has(sessionId);
          if (hasWaitingApproval && !wasWaiting) {
            const next = new Set(prev);
            next.add(sessionId);
            waitingApprovalSessionIdsRef.current = next;
            setWaitingApprovalSessionIds(next);
          } else if (!hasWaitingApproval && wasWaiting) {
            const next = new Set(prev);
            next.delete(sessionId);
            waitingApprovalSessionIdsRef.current = next;
            setWaitingApprovalSessionIds(next);
          }
        }
        if (workflowStatus) {
          setSessionWorkflowStatusIndicators(sessionId, workflowStatus);
        }
      })().finally(() => {
        if (
          sessionRunningIndicatorRequestsRef.current.get(sessionId) === request
        ) {
          sessionRunningIndicatorRequestsRef.current.delete(sessionId);
        }
      });
      sessionRunningIndicatorRequestsRef.current.set(sessionId, request);
      return request;
    },
    [
      loadSessionWorkflowStatus,
      setSessionRunningIndicator,
      setSessionWorkflowStatusIndicators,
      setWaitingApprovalSessionIds,
    ],
  );

  useEffect(() => {
    if (sessionsAsync.source !== 'api') return;

    const runningSidebarSessionIds = sessionsAsync.data
      .filter(
        (session) =>
          (session.id !== activeSessionId ||
            Boolean(session.hasPendingApproval)) &&
          Boolean(
            session.hasRunningAgent ||
              hasRunningWorkflowActivity(session) ||
              session.hasPendingWorkflowInput ||
              session.hasPendingWorkflowReview ||
              session.hasWorkflowError ||
              session.hasPendingApproval,
          ),
      )
      .map((session) => session.id);
    if (runningSidebarSessionIds.length === 0) return;

    const refreshRunningSidebarSessions = () => {
      for (const sessionId of runningSidebarSessionIds) {
        void refreshSessionRunningIndicators(sessionId);
      }
      scheduleInboxRefresh();
    };

    const intervalId = window.setInterval(
      refreshRunningSidebarSessions,
      SIDEBAR_RUNNING_INDICATOR_POLL_MS,
    );
    return () => window.clearInterval(intervalId);
  }, [
    activeSessionId,
    refreshSessionRunningIndicators,
    scheduleInboxRefresh,
    sessionsAsync.data,
    sessionsAsync.source,
  ]);

  useEffect(() => {
    const onChanged = (event: Event) => {
      const detail = (event as CustomEvent<ExecutorApprovalChangedDetail>)
        .detail;
      if (!detail?.sessionId) return;
      if (detail.type === 'executor_approval_requested') {
        const prev = pendingApprovalSessionIdsRef.current;
        if (!prev.has(detail.sessionId)) {
          const next = new Set(prev);
          next.add(detail.sessionId);
          pendingApprovalSessionIdsRef.current = next;
          setPendingApprovalSessionIds(next);
        }
      } else {
        scheduleInboxRefresh();
        void refreshSessionRunningIndicators(detail.sessionId);
      }
    };
    window.addEventListener(EXECUTOR_APPROVAL_CHANGED_EVENT, onChanged);
    return () =>
      window.removeEventListener(EXECUTOR_APPROVAL_CHANGED_EVENT, onChanged);
  }, [
    scheduleInboxRefresh,
    setPendingApprovalSessionIds,
    refreshSessionRunningIndicators,
  ]);

  const resetWorkspaceChanges = useCallback(() => {
    workspaceChangesRequestIdRef.current += 1;
    setWorkspaceChangesAsync(initialAsync(null));
  }, []);

  const refreshWorkspaceChanges = useCallback(
    async (
      sessionId: string,
      path: string,
      includeDiff?: boolean,
    ): Promise<void> => {
      const requestId = workspaceChangesRequestIdRef.current + 1;
      workspaceChangesRequestIdRef.current = requestId;
      setWorkspaceChangesAsync(beginLoad);
      try {
        const resp = await chatSessionsApi.getWorkspaceChanges(
          sessionId,
          path,
          includeDiff,
        );
        if (workspaceChangesRequestIdRef.current !== requestId) return;
        setWorkspaceChangesAsync(succeed(resp));
      } catch (err) {
        if (workspaceChangesRequestIdRef.current !== requestId) return;
        setWorkspaceChangesAsync((prev) => fail(prev, err, null));
      }
    },
    [],
  );

  const refreshAll = useCallback(async (): Promise<void> => {
    await refreshProjects();
    await Promise.all([
      refreshSessions(),
      refreshArchivedSessions(),
      refreshProviders(),
      refreshSkills(),
      refreshConfig(),
      refreshMembers(),
      refreshMessages(),
      refreshMemberQueues(),
      refreshInbox(),
    ]);
  }, [
    refreshSessions,
    refreshArchivedSessions,
    refreshProjects,
    refreshProviders,
    refreshSkills,
    refreshConfig,
    refreshMembers,
    refreshMessages,
    refreshMemberQueues,
    refreshInbox,
  ]);

  // Initial load: hydrate local mock API data first, then try backend-backed
  // resources. Backend failures keep the mock API payload visible.
  useEffect(() => {
    if (initialRefreshStartedRef.current) return;
    initialRefreshStartedRef.current = true;
    void (async () => {
      const bootstrap = await mockFrontendApi.getWorkspaceBootstrap();
      applyMockBootstrap(bootstrap);
      try {
        await refreshAll();
      } finally {
        initialRefreshCompletedRef.current = true;
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const { mapBackendChatMessage, upsertStreamedMessage } =
    useWorkspaceChatRuntime({
      ...workspaceState,
      mergeMemberQueueSnapshot,
      refreshMemberQueues,
      refreshMembers,
      refreshMessages,
      refreshSessionRunningIndicators,
      refreshSessionWorkflowStatus,
      refreshSessions,
      refreshWorkspaceChanges,
      scheduleInboxRefresh,
    });

  // ---------------------------------------------------------------------------
  // i18n
  // ---------------------------------------------------------------------------

  const t = useCallback(
    (key: string, replacements?: Record<string, string | number>): string => {
      const dict = i18nDict[locale] || i18nDict['en'];
      let val = dict[key] || i18nDict['en'][key] || key;
      if (replacements) {
        Object.entries(replacements).forEach(([k, v]) => {
          val = val.replace(`{${k}}`, String(v));
        });
      }
      return val;
    },
    [locale],
  );

  const sessions = sessionsAsync.data;
  const projects = projectsAsync.data;
  const members = membersAsync.data;
  const providers = providersAsync.data;
  const activeSessionQueues = activeSessionId
    ? Object.values(memberQueuesBySessionAgentId).filter(
        (queue) => queue.session_id === activeSessionId,
      )
    : [];
  const activeSessionMessages = activeSessionId
    ? filterMessagesForSession(
        activeSessionId,
        allMessages[activeSessionId] ?? [],
      )
    : [];
  // Conversation projection: persisted messages plus delivery cards sourced
  // directly from the delivery reducer (no hydration gate, no optimistic
  // placeholders).
  const activeSessionDeliveryCards = activeSessionId
    ? deliveryCardsForSession(chatDeliveryRuntime, activeSessionId).map(
        deliveryCardToMessage,
      )
    : [];
  const activeSessionMessageSnapshot = activeSessionId
    ? mergePersistedWithDeliveryCards(
        activeSessionMessages.filter((message) => !message.isAgentRunning),
        activeSessionDeliveryCards,
      )
    : [];
  const messages = activeSessionId
    ? filterQueuedUserMessagesFromSnapshot(
        activeSessionMessageSnapshot,
        activeSessionQueues,
        activeSessionId,
      )
    : [];
  // Quotes of messages that are not loaded (earlier than the loaded pages):
  // read those messages once so the quotes still show.
  const referenceFetchesRef = useRef(new Set<string>());
  const activeSessionStoredMessages = activeSessionId
    ? allMessages[activeSessionId]
    : undefined;
  useEffect(() => {
    if (!activeSessionId || !activeSessionStoredMessages) return;
    const missing = missingReferenceIds(activeSessionStoredMessages)
      .filter((id) => !referenceFetchesRef.current.has(id))
      .slice(0, 20);
    if (missing.length === 0) return;
    for (const id of missing) referenceFetchesRef.current.add(id);
    const sid = activeSessionId;
    void Promise.allSettled(missing.map((id) => chatMessagesApi.get(id))).then(
      (results) => {
        results.forEach((result, index) => {
          // A failure that may pass (offline) is tried again later; a
          // message that is gone is not asked for again.
          if (result.status === 'rejected' && isTransientRequestError(result.reason)) {
            referenceFetchesRef.current.delete(missing[index]);
          }
        });
        // Names and models are the open chat's: map only for it.
        if (activeSessionIdRef.current !== sid) {
          for (const id of missing) referenceFetchesRef.current.delete(id);
          return;
        }
        const found = results.flatMap((result) =>
          result.status === 'fulfilled' ? [result.value] : [],
        );
        if (found.length === 0) return;
        rememberReferencedMessages(mapPagedMessages(found));
        setAllMessages((prev) =>
          prev[sid]
            ? { ...prev, [sid]: resolveMessageReferences(prev[sid]) }
            : prev,
        );
      },
    );
  }, [activeSessionId, activeSessionStoredMessages, mapPagedMessages, setAllMessages]);
  const messagesHasMore = activeSessionId
    ? (messagesHasMoreBySession[activeSessionId] ?? false)
    : false;

  const queuedUserMessagesById = activeSessionId
    ? queuedUserMessagesByIdFromSnapshot(
        activeSessionMessageSnapshot,
        activeSessionQueues,
        activeSessionId,
      )
    : {};

  // ---------------------------------------------------------------------------
  // sendMessage: try the real API first; fall back to mock cascade when the
  // backend is unavailable, the session is mock-only, or the request errors.
  // ---------------------------------------------------------------------------

  const dispatchMockReply = (
    text: string,
    sessionId = activeSessionIdRef.current,
  ) => {
    const words = text.split(/\s+/);
    const mentions = words.filter((w) => w.startsWith('@'));
    let responderMention = '@claude';
    if (mentions.length > 0) {
      responderMention = mentions[0].toLowerCase();
    } else if (
      text.toLowerCase().includes('bug') ||
      text.toLowerCase().includes('fix')
    ) {
      responderMention = '@codex';
    } else if (
      text.toLowerCase().includes('test') ||
      text.toLowerCase().includes('check')
    ) {
      responderMention = '@qa';
    } else if (
      text.toLowerCase().includes('front') ||
      text.toLowerCase().includes('css') ||
      text.toLowerCase().includes('ui')
    ) {
      responderMention = '@frontend';
    }

    let responderName = responderMention;
    let responderAvatar = 'CL';
    let responderLabel = 'Claude';
    if (responderMention === '@codex') {
      responderAvatar = 'CO';
      responderName = '@codex';
      responderLabel = 'Codex';
    } else if (responderMention === '@frontend') {
      responderAvatar = 'FE';
      responderName = '@frontend';
      responderLabel = 'Cursor';
    } else if (responderMention === '@qa') {
      responderAvatar = 'QA';
      responderName = '@qa';
      responderLabel = 'Gemini';
    } else if (responderMention === '@lead' || responderMention === '@claude') {
      responderAvatar = 'LD';
      responderName = '@lead';
      responderLabel = 'Claude';
    }

    const thinMsgId = `msg-thin-${Date.now()}`;
    const sid = sessionId;
    const thinkingMsg: Message = {
      id: thinMsgId,
      sessionId: sid,
      avatar: responderAvatar,
      sender: responderName,
      model: responderLabel,
      time: 'just now',
      text: '',
      isThinking: true,
    };

    setTimeout(() => {
      setAllMessages((prev) => {
        const cur = filterMessagesForSession(sid, prev[sid] ?? []);
        return { ...prev, [sid]: [...cur, thinkingMsg] };
      });
      setTimeout(() => {
        const candidates =
          mockAgentRepliesByMention[responderMention] ||
          mockAgentRepliesByMention['default'];
        const idx = Math.floor(Math.random() * candidates.length);
        const replyText = candidates[idx];
        const costVal = (Math.random() * 0.12 + 0.02).toFixed(3);
        const tokenNum = Math.floor(Math.random() * 1500 + 400);
        const realReplyMsg: Message = {
          id: `msg-agent-${Date.now()}`,
          sessionId: sid,
          avatar: responderAvatar,
          sender: responderName,
          model: responderLabel,
          time: 'just now',
          text: replyText,
          cost: `$${costVal} 路 ${tokenNum} tokens`,
        };
        setAllMessages((prev) => {
          const cur = filterMessagesForSession(sid, prev[sid] ?? []);
          const base = cur.filter((m) => m.id !== thinMsgId);
          return { ...prev, [sid]: [...base, realReplyMsg] };
        });
        setWeeklyCost((prev) =>
          parseFloat((prev + parseFloat(costVal)).toFixed(2)),
        );
      }, 1500);
    }, 600);
  };

  const { dispatchAcknowledgements, requestDispatchAcknowledgement } = useDispatchAcknowledgements();

  // Text and options of sends the backend refused, for "Send again".
  const failedSendsRef = useRef(
    new Map<string, { text: string; options: SendMessageOptions }>(),
  );

  const sendMessageToSession = (
    sessionId: string,
    text: string,
    options: SendMessageOptions = {},
  ) => {
    if (!text.trim() || !sessionId) {
      options.onSettled?.(false);
      return;
    }

    const sid = sessionId;
    const effectiveChatInputMode =
      options.chatInputMode ??
      chatInputModeBySessionId[sid] ??
      (sid === activeSessionIdRef.current
        ? chatInputMode
        : DEFAULT_CHAT_INPUT_MODE);
    const explicitMentions = extractAgentMentions(text);
    const hasExplicitMentions = explicitMentions.length > 0;
    const hasRouteMentionOverride =
      options.routeMentions !== undefined && options.routeMentions.length > 0;
    const routeMentions = resolveUserMessageMentions(
      text,
      effectiveChatInputMode,
      options.routeMentions,
    );
    const visibleMentions =
      effectiveChatInputMode === 'workflow' &&
      !hasExplicitMentions &&
      !hasRouteMentionOverride
        ? []
        : routeMentions;
    const userMsgId = options.clientMessageId ?? createClientMessageId();
    const userMsg: Message = {
      id: userMsgId,
      sessionId: sid,
      avatar: 'YOU',
      sender: 'You',
      time: 'just now',
      createdAt: new Date().toISOString(),
      text,
      isUser: true,
      clientMessageId: userMsgId,
      mentions: visibleMentions,
      quotedMessage: options.quotedMessage,
      referenceMessageId: options.quotedMessage?.id,
    };
    const shouldPersistToBackend =
      sessionsAsync.source === 'api' || options.persistToBackend === true;
    // Runtime state comes from authoritative backend deliveries (the send
    // response snapshot and stream events) through the delivery reducer.
    // No optimistic agent placeholders are staged locally anymore.
    setAllMessages((prev) => {
      const cur = filterMessagesForSession(sid, prev[sid] ?? []);
      return { ...prev, [sid]: [...cur, userMsg] };
    });

    // Mock-only session (e.g., backend offline): use the local cascade.
    if (!shouldPersistToBackend) {
      dispatchMockReply(text, sid);
      options.onSettled?.(true);
      return;
    }

    // Real backend: runtime state comes from the message response and stream.
    const meta: { [key: string]: JsonValue } = {
      app_language: locale,
      chat_input_mode: effectiveChatInputMode,
    };
    if (effectiveChatInputMode === 'workflow') {
      meta.chat_input_mode = 'workflow';
    }
    const shouldPersistRouteMentions =
      routeMentions.length > 0 &&
      (effectiveChatInputMode !== 'workflow' ||
        hasExplicitMentions ||
        hasRouteMentionOverride);
    if (shouldPersistRouteMentions) {
      meta.mentions = routeMentions;
    }
    meta.client_message_id = userMsgId;
    if (options.independent) {
      meta.independent = true;
    }
    if (options.handoffReleaseOf) {
      meta.handoff_release_of = options.handoffReleaseOf;
    }
    if (options.quotedMessage) {
      meta.reference = { message_id: options.quotedMessage.id };
    }
    const workflowLeadAgentId =
      options.workflowLeadAgentId !== undefined
        ? options.workflowLeadAgentId
        : effectiveChatInputMode === 'workflow'
          ? workflowRouteAgentIdRef.current
          : null;

    const persistMessage = async (force = false, acknowledgedIds: string[] = []) => {
      await syncSessionLeadAgent(sid, workflowLeadAgentId);
      return chatMessagesApi.send(sid, {
        sender_type: 'user',
        sender_id: null,
        content: text,
        meta,
        force,
        ...(acknowledgedIds.length ? { acknowledged_ids: acknowledgedIds } : {}),
      });
    };

    persistMessage()
      .then((response) => {
        const incomingMessage = mapBackendChatMessage(response.message);
        upsertStreamedMessage(sid, incomingMessage);
        applyChatRuntimeSnapshot(response.runtime);
        options.onSettled?.(true);
      })
      .catch((err) => {
        if (err instanceof NeedsAckError) {
          requestDispatchAcknowledgement(
            sid,
            err.pending,
            async () => {
              const response = await persistMessage(true, err.pending.items.map(item => item.id));
              upsertStreamedMessage(sid, mapBackendChatMessage(response.message));
              applyChatRuntimeSnapshot(response.runtime);
              options.onSettled?.(true);
            },
            // Cancelled: the message is kept as unsent, to retry or discard.
            () => markSendFailed(t('chat.dispatchCancelled'), false),
          );
          return;
        }
        markSendFailed(err instanceof Error && err.message ? err.message : t('chat.sendFailed'));
      });

    function markSendFailed(reason: string, notify = true) {
      const current = filterMessagesForSession(sid, allMessagesRef.current[sid] ?? []);
      const outcome = failedSendOutcome(current, userMsgId, options);
      if (outcome === 'arrived') {
        // Saved after all (the answer was lost, the stream brought it).
        options.onSettled?.(true);
        return;
      }
      options.onSettled?.(false);
      if (notify) showToast(`${t('chat.sendFailed')}: ${reason}`, 'warning');
      if (outcome === 'drop') {
        // The caller's own button is the one way to send it again.
        removeLocalMessage(sid, userMsgId);
        return;
      }
      // The message stays marked unsent, to be sent again under the same
      // id or dropped. It is never answered locally, which would look
      // like a real reply.
      failedSendsRef.current.set(userMsgId, { text, options });
      setAllMessages((prev) => {
        const current = filterMessagesForSession(sid, prev[sid] ?? []);
        const failed = { ...userMsg, sendFailed: reason };
        const hasUserMessage = current.some(
          (message) => userMessageClientId(message) === userMsgId,
        );
        return {
          ...prev,
          [sid]: hasUserMessage
            ? current.map((message) =>
                userMessageClientId(message) === userMsgId ? failed : message,
              )
            : [...current, failed],
        };
      });
    }
  };

  const removeLocalMessage = (sessionId: string, messageId: string) => {
    failedSendsRef.current.delete(messageId);
    setAllMessages((prev) => ({
      ...prev,
      [sessionId]: filterMessagesForSession(sessionId, prev[sessionId] ?? []).filter(
        (message) => message.id !== messageId,
      ),
    }));
  };

  const retryFailedMessage = (sessionId: string, messageId: string) => {
    const failed = failedSendsRef.current.get(messageId);
    if (!failed) return;
    removeLocalMessage(sessionId, messageId);
    // Same id: if the first try was saved, the backend returns that one.
    sendMessageToSession(sessionId, failed.text, {
      ...failed.options,
      clientMessageId: messageId,
    });
  };

  const discardFailedMessage = (sessionId: string, messageId: string) =>
    removeLocalMessage(sessionId, messageId);

  const sendMessage = (text: string, options: SendMessageOptions = {}) => {
    sendMessageToSession(activeSessionIdRef.current, text, options);
  };

  const addMemberToOrganization = (name: string, model: string) => {
    if (!name) return;
    const cleanName = name.startsWith('@') ? name : `@${name}`;
    const monogram = name.replaceAll('@', '').substring(0, 2).toUpperCase();
    const newM: Member = {
      id: `mem-${Date.now()}`,
      avatar: monogram,
      status: 'i',
      name: cleanName,
      roleDetail: `${model} 路 idle`,
      modelName: model,
    };
    setMembers((prev) => [...prev, newM]);
    showToast(
      `Added agent ${cleanName} equipped with ${model} engine!`,
      'success',
    );
  };

  const addProviderToKeychain = (name: string, key: string) => {
    if (!name) return;
    const mono = name.substring(0, 2).toUpperCase();
    const mask = key ? `${key.substring(0, 4)}************` : 'sk-************';
    const newProv: Provider = {
      id: `prov-${Date.now()}`,
      monogram: mono,
      name,
      keyMask: mask,
      lastUsed: 'Just configured',
      active: true,
    };
    setProviders((prev) => [...prev, newProv]);
    showToast(
      `Connected ${name} endpoint securely inside local keychain!`,
      'success',
    );
  };

  return (
    <WorkspaceContext.Provider
      value={{
        dispatchAcknowledgements,
        requestDispatchAcknowledgement,
        theme,
        paperScheme,
        themePreference,
        setTheme,
        locale,
        setLocale,
        chatMessageFontSize,
        setChatMessageFontSize,
        members,
        setMembers,
        sessions,
        setSessions,
        projects,
        projectsAsync,
        selectedProjectId,
        setSelectedProjectId,
        refreshProjects,
        createProject,
        messages,
        memberQueuesBySessionAgentId,
        queuedUserMessagesById,
        workflowRuntimeLinesByExecution,
        activeSessionId,
        setActiveSessionId,
        chatInputMode,
        setChatInputMode,
        setSessionChatInputMode,
        ensureWorkflowRouteToMainAgent,
        mainAgentName,
        providers,
        setProviders,
        strategies,
        selectedStrategyId,
        setSelectedStrategyId,
        selectedOnboardType,
        setSelectedOnboardType,
        smartRouting,
        setSmartRouting,
        showCost,
        setShowCost,
        showExplanation,
        setShowExplanation,
        warnOverDollar,
        setWarnOverDollar,
        weeklyCost,
        weeklySaved,
        earlyBirdLeft,
        setEarlyBirdLeft,
        isAddMemberModalOpen,
        setIsAddMemberModalOpen,
        isAddProviderModalOpen,
        setIsAddProviderModalOpen,

        sendMessage,
        sendMessageToSession,
        retryFailedMessage,
        discardFailedMessage,
        addMemberToOrganization,
        addProviderToKeychain,

        t,
        toast,
        showToast,
        activeSettingsTab,
        setActiveSettingsTab,

        sessionsAsync,
        refreshSessions,
        archivedSessionsAsync,
        refreshArchivedSessions,
        renameSession,
        archiveSession,
        pinSession,
        reorderSessions,
        deleteSession,
        clearSessionHistory,
        restoreSession,
        messagesAsync,
        refreshMessages,
        messagesHasMore,
        loadEarlierMessages,
        loadMessagesSince,
        markSessionAgentStopped,
        refreshMemberQueues,
        deleteQueuedMessage,
        continueMemberQueue,
        membersAsync,
        refreshMembers,
        providersAsync,
        refreshProviders,
        skills: skillsAsync.data,
        skillsAsync,
        refreshSkills,
        config: configAsync.data,
        configAsync,
        refreshConfig,
        saveConfigPatch,
        environment,
        inboxSummaryAsync,
        inboxItemsAsync,
        refreshInbox,
        markInboxItemRead,
        markInboxItemsRead,
        markAllInboxRead,
        archiveInboxItem,
        workflowCard: workflowCardAsync.data,
        workflowCardAsync,
        refreshWorkflowCard,
        refreshSessionWorkflowStatus,
        workspaceChanges: workspaceChangesAsync.data,
        workspaceChangesAsync,
        refreshWorkspaceChanges,
        resetWorkspaceChanges,
        refreshAll,
      }}
    >
      {children}
    </WorkspaceContext.Provider>
  );
};

export const useWorkspace = () => {
  const context = useContext(WorkspaceContext);
  if (!context) {
    throw new Error('useWorkspace must be used inside a WorkspaceProvider');
  }
  return context;
};