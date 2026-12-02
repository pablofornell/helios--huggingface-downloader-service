import './app.css';
import { mount } from 'svelte';
import App from './App.svelte';

async function start() {
  // `import.meta.env.DEV` is false in a build, so the mock never reaches the bundle.
  if (import.meta.env.DEV && import.meta.env.VITE_MOCK === '1') {
    const { installMock } = await import('./mock');
    installMock();
  }
  mount(App, { target: document.getElementById('app')! });
}

void start();
