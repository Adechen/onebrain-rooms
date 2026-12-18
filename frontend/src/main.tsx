import {StrictMode} from 'react';
import {createRoot} from 'react-dom/client';
import App from '@/App';
import { installKeyboardViewport } from '@/lib/keyboardViewport';
import { installThemeColor } from '@/lib/themeColor';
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
// Browsers only: the Mac app draws its own title bar.
if (!('__TAURI__' in window)) installThemeColor();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
