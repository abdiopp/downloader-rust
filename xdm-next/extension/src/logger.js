// Tiny prefixed logger so background messages are easy to spot in the
// service-worker console.
const PREFIX = '[XDM]';

export const log = (...args) => console.log(PREFIX, ...args);
export const warn = (...args) => console.warn(PREFIX, ...args);
export const error = (...args) => console.error(PREFIX, ...args);
