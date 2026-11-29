import { z } from "zod";

// Our Content-Security-Policy forbids eval (`script-src 'self'`). Zod would
// otherwise probe `new Function` on first use to pick a faster parser; the
// probe fails safely but the browser reports it as a CSP violation. Imported
// first in main.tsx, before any schema runs.
z.config({ jitless: true });
