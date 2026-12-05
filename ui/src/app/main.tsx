import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { loadBackend } from '../backend';
import '../styles/tokens.css';
import '../styles/base.css';
import '../styles/components.css';
import '../styles/window.css';
import '../styles/pages.css';
import { App } from './App';
import { installPress } from '../lib/press';
import { initStore } from './store';

installPress();
const backend = await loadBackend();
await initStore(backend);
// Fonts first: the wordmark and the home headline must not jump when Bodoni arrives.
await Promise.all([document.fonts.load('italic 26px "Bodoni Moda"'), document.fonts.load('26px "Bodoni Moda"')]).catch(() => undefined);

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
