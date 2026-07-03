// Service worker entry point (ES module).
// Instantiate the app and wire up all Chrome events.

import { App } from './app.js';
import { log } from './logger.js';

const app = new App();
app.init().then(() => log('background ready'));

// Keep a reference on the global so the worker isn't collected as unused.
globalThis.__xdm = app;
