// `vite build` for the Docker image, which has Bun and no Node: SvelteKit leaves a
// `tsc --api` process open, and Bun waits for it forever. A failed build throws before
// the exit, so it still ends with 1. Bun 1.3.0 crashes here on a Mac; 1.5.0 is fine.
import { createBuilder } from 'vite';

await (await createBuilder()).buildApp();
process.exit();
