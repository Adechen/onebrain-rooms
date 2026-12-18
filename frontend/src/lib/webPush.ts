import { handleApiResponse, jsonBody, makeRequest } from './apiCore';
import type {
  PushPublicKeyResponse,
  PushStatusResponse,
  PushTestResponse,
} from '../../../shared/types';

/** Why push cannot work here, or null when it can. */
export type PushUnavailableReason = 'insecure' | 'unsupported' | 'not-installed' | null;

const isIos = () =>
  /iPad|iPhone|iPod/.test(navigator.userAgent) ||
  (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);

const isStandalone = () =>
  window.matchMedia?.('(display-mode: standalone)').matches ||
  (navigator as Navigator & { standalone?: boolean }).standalone === true;

export const pushUnavailableReason = (): PushUnavailableReason => {
  if (!window.isSecureContext) return 'insecure';
  // iOS only offers push to a page opened from the Home Screen.
  if (isIos() && !isStandalone()) return 'not-installed';
  if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) {
    return 'unsupported';
  }
  return null;
};

const base64UrlToBytes = (value: string): Uint8Array<ArrayBuffer> => {
  const padded = value.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(value.length / 4) * 4, '=');
  const raw = atob(padded);
  const bytes = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i += 1) bytes[i] = raw.charCodeAt(i);
  return bytes;
};

const registration = () => navigator.serviceWorker.register('/sw.js');

/** This device's subscription, if it has one the server still knows. */
export const currentPushSubscribed = async (): Promise<boolean> => {
  if (pushUnavailableReason()) return false;
  const existing = await navigator.serviceWorker.getRegistration('/');
  const subscription = await existing?.pushManager.getSubscription();
  if (!subscription) return false;
  const status = await handleApiResponse<PushStatusResponse>(
    await makeRequest('/api/push/status', {
      method: 'POST',
      body: jsonBody({ endpoint: subscription.endpoint }),
    }),
  );
  return status.subscribed;
};

/** Ask for permission, subscribe this device and register it with OneBrain. */
export const enablePush = async (): Promise<void> => {
  const permission = await Notification.requestPermission();
  if (permission !== 'granted') throw new Error('permission-denied');
  const reg = await registration();
  await navigator.serviceWorker.ready;
  const { public_key } = await handleApiResponse<PushPublicKeyResponse>(
    await makeRequest('/api/push/public-key'),
  );
  let subscription = await reg.pushManager.getSubscription();
  if (subscription) {
    // A subscription made for another server key cannot be reused.
    await subscription.unsubscribe();
  }
  subscription = await reg.pushManager.subscribe({
    userVisibleOnly: true,
    applicationServerKey: base64UrlToBytes(public_key),
  });
  await handleApiResponse<void>(
    await makeRequest('/api/push/subscribe', {
      method: 'POST',
      body: jsonBody(subscription.toJSON()),
    }),
  );
};

export const disablePush = async (): Promise<void> => {
  const existing = await navigator.serviceWorker.getRegistration('/');
  const subscription = await existing?.pushManager.getSubscription();
  if (!subscription) return;
  await handleApiResponse<void>(
    await makeRequest('/api/push/unsubscribe', {
      method: 'POST',
      body: jsonBody({ endpoint: subscription.endpoint }),
    }),
  );
  await subscription.unsubscribe();
};

export const sendTestPush = async (): Promise<number> =>
  (
    await handleApiResponse<PushTestResponse>(
      await makeRequest('/api/push/test', { method: 'POST' }),
    )
  ).delivered;

const navigateToSession = (sessionId: string) =>
  window.dispatchEvent(new CustomEvent('openteams:navigate-session', { detail: sessionId }));

/** The chat a tapped notification started the app with, until App opens it. */
let pendingSessionId: string | null = null;

/** The chat to open for a notification tap that started the app; once only. */
export const takePendingPushSession = (): string | null => {
  const sessionId = pendingSessionId;
  pendingSessionId = null;
  return sessionId;
};

/**
 * Open the chat a tapped notification belongs to: by message when the app is
 * already open, or from `?session=` (via `takePendingPushSession`) when the
 * tap started it.
 */
export const installPushNavigation = () => {
  if ('serviceWorker' in navigator) {
    navigator.serviceWorker.addEventListener('message', (event) => {
      const data = event.data as { type?: string; sessionId?: string } | null;
      if (data?.type === 'onebrain:navigate-session' && data.sessionId) {
        navigateToSession(data.sessionId);
      }
    });
  }
  const url = new URL(window.location.href);
  const sessionId = url.searchParams.get('session');
  if (!sessionId) return;
  url.searchParams.delete('session');
  window.history.replaceState(window.history.state, '', url.toString());
  pendingSessionId = sessionId;
};
