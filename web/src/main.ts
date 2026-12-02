import '@fontsource-variable/source-sans-3';
import '@fontsource/ibm-plex-mono';
import './app.css';
import { mount } from 'svelte';
import App from './App.svelte';

const app = mount(App, { target: document.getElementById('app')! });

export default app;
