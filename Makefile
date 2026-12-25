.DEFAULT_GOAL := check
MANIFESTS := $(wildcard plugins/wasm/*/manifest.json)
.PHONY: build check
build:
	@set -e; for manifest in $(MANIFESTS); do "$$(dirname "$$manifest")/build.sh"; done
	node scripts/package.mjs
	cd artifacts/source-plugins && sha256sum -c SHA256SUMS

check: build
	@set -e; for manifest in $(MANIFESTS); do \
		cargo test --locked --manifest-path "$$(dirname "$$manifest")/Cargo.toml"; \
	done
	node --test tests/wasm-contract.test.mjs
