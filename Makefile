# Convenience shortcuts (Linux/macOS). Every target just calls a script in
# scripts/ — the scripts are the real interface and are documented in docs/DEV.md.
# Windows: use the scripts\*.ps1 equivalents or Git Bash.
.PHONY: help setup doctor clean-stale check quick e2e test fmt run css cross pi-zero package sbom deny fuzz vendor clean

help:            ## list targets
	@grep -E '^[a-z-]+:.*##' Makefile | sed 's/:.*##/\t/'

setup:           ## one-time dev setup for this machine (scripts/bootstrap.sh)
	scripts/bootstrap.sh
doctor:          ## environment report with fixes
	scripts/doctor.sh
check:           ## the gate: fmt + clippy + tests + scripts + CSS (+ cargo-deny if installed)
	scripts/check.sh
quick:           ## fmt + unit tests
	scripts/check.sh --quick
e2e:             ## check + Docker end-to-end suite
	scripts/check.sh --e2e
test:            ## unit tests
	bash -c 'source scripts/rust-env.sh >/dev/null && cargo test --workspace'
fmt:             ## format all code
	bash -c 'source scripts/rust-env.sh >/dev/null && cargo fmt --all'
run:             ## local server with test pattern (see docs/DEV.md)
	scripts/dev-server.sh
css:             ## rebuild the GUI stylesheet (Tailwind)
	scripts/build-css.sh
cross:           ## static release builds for all Pi/Linux targets -> dist/prod/bin/
	scripts/build-all.sh
pi-zero:         ## static build for the Pi Zero W only
	scripts/build-all.sh arm-unknown-linux-musleabihf
package:         ## .deb and .rpm packages (server, headless client, viewer) from dist/prod/bin/ -> dist/prod/packages/
	scripts/package.sh all
sbom:            ## CycloneDX SBOM of all crates -> dist/prod/sbom.cdx.json
	bash -c 'source scripts/rust-env.sh >/dev/null && cargo xtask sbom -o dist/prod/sbom.cdx.json'
deny:            ## supply-chain check: licenses, advisories, sources (needs cargo-deny)
	bash -c 'source scripts/rust-env.sh >/dev/null && cargo deny --locked check'
fuzz:            ## 60 s of coverage-guided fuzzing per target (nightly + cargo-fuzz)
	bash -c 'source scripts/rust-env.sh >/dev/null && cd fuzz && for t in $$(cargo +nightly fuzz list); do cargo +nightly fuzz run --target-dir "$$TAPKVM_CACHE/target-fuzz" $$t -- -max_total_time=60 || exit 1; done'
vendor:         ## vendor all crates for offline builds
	scripts/vendor.sh
clean-stale:     ## sweep cache build folders over 20 GB and keep the last 30 check logs
	scripts/clean-stale.sh
clean:           ## remove all build output and dist/ (keeps the toolchain and crate caches)
	scripts/clean-stale.sh --purge
