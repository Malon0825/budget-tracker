import '@fontsource-variable/plus-jakarta-sans';
import './lib/styles/tokens.css';
import './lib/styles/base.css';
import './lib/styles/motion.css';
import './lib/styles/liquid.css';
import './lib/styles/transitions.css';
import { mount } from 'svelte';
import App from './App.svelte';
import { startInsets } from './lib/insets';
import { installErrorForwarding } from './lib/diag';

installErrorForwarding();

startInsets();

const app = mount(App, { target: document.getElementById('app')! });

export default app;
