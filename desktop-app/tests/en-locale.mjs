// The fake pages speak English, whatever the machine's language: Node (21+)
// has a navigator of its own that reports the OS locale (ru-RU on Anton's
// PC), and i18n.js reads it as soon as a document exists. Imported first by
// fake-dom.mjs and by tests that build their own page.
Object.defineProperty(globalThis, 'navigator', {
    value: { language: 'en-US', languages: ['en-US'] },
    configurable: true,
    writable: true,
});
