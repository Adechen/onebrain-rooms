import {StrictMode} from 'react';
import {createRoot} from 'react-dom/client';
import App from '@/App';
import { installKeyboardViewport } from '@/lib/keyboardViewport';
import { applyLaunchMute } from '@/lib/speech';
import { installPushNavigation } from '@/lib/webPush';
import './index.css';
import './styles/ui-theme.css';
import './styles/ui-chat.css';
import './styles/ui-paper-dark.css';

const isMacOsTauri =
  '__TAURI__' in window && /Mac/.test(window.navigator.platform);

if (isMacOsTauri) {
  document.documentElement.dataset.tauriPlatform = 'macos';
}

installPushNavigation();
installKeyboardViewport();
// Opening the app never starts out loud unless the user opted out.
applyLaunchMute();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
