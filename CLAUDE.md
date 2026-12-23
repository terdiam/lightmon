# lightmon

Rust server and agent, SvelteKit UI. Setup and commands are in README.md.

## Stage gate

Work goes stage by stage. A stage is closed only when all of this is true;
until then the next stage does not start.

1. **Validation.** Every value that crosses a trust boundary (agent payload, API
   request, file, command output, provider reply) is checked for type, range and
   size, and bad input has a test showing it is refused.
2. **Tests.** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
   `cargo test -- --include-ignored` (needs `DATABASE_URL`), `bun test` and
   `bun run build` all pass. New logic has its own test.
3. **Proof.** The feature ran against the real thing, not only a mock: a real
   service, container, VM or browser. Compare the numbers with an independent
   source (`free`, `df`, `docker stats`, `kubectl`).
4. **UI.** Pages show real data and are looked at in a browser, wide and narrow,
   light and dark, with no console errors. No mock data.
5. **Record.** Add the stage to `docs/verification.md`: what was run, the result,
   and what could not be proven here and why. Never write "works" for something
   that was not run.

If a check fails, fix it and run the whole gate again. If proof needs hardware or
an account that is not available, test with captured real output, list it as
"not proven" in the record, and continue.
