// ══════════════════════════════════════════════════════════════════════
// The landscape library's own pages (model.js TOOLS): each is a function of
// the browser's context — { toast(text), menu(at, items), status(), layout }
// — that returns the page's node (or a promise of it). The node may carry
// `__after()` (called once it is in the document), `__refresh()` (the
// browser asks for fresh data; the page is not built again) and `__leave()`
// (called before another page takes its place: timers, frames and listeners
// end there). A page with places of its own (Discovery) may also carry
// `__head` (its controls for the window's head, when the context says
// `head`) and `__nav` ({ canBack, back, canForward, forward, home, crumbs }),
// which the head's arrows and path walk; it calls the context's
// `navChanged()` when its place changes.
// ══════════════════════════════════════════════════════════════════════

import { conversionsPage } from './conversions.js';
import { visualizerPage } from './visualizer.js';
import { analyzerPage } from './analyzer.js';
import { organizerPage } from './organizer.js';
import { soundstagePage } from './soundstage.js';
import { discoveryPage } from './discovery.js';
import { topPage, recentPage } from './top.js';

export const TOOL_PAGES = {
    discovery: discoveryPage,
    conversions: conversionsPage,
    organizer: organizerPage,
    top: topPage,
    recent: recentPage,
    analyzer: analyzerPage,
    soundstage: soundstagePage,
    visualizer: visualizerPage,
};
