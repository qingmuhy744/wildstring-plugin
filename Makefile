.DEFAULT_GOAL := check
NODE_DIR := plugins/node-runtime
PACKAGES := artifacts/source-plugins

.PHONY: check build v2 v3 node-runtime test-v2 test-v3 audit source-providers-check
check: test-v2 test-v3

build: v2 v3
	cd $(PACKAGES) && sha256sum wildstring-*.zip > SHA256SUMS

node-runtime:
	npm --prefix $(NODE_DIR) ci --ignore-scripts --no-audit
	node scripts/build_source_runtimes.mjs

v2: node-runtime
	uv run --frozen python scripts/package_source_plugins.py --output-dir $(PACKAGES)

v3:
	./plugins/wasm/netease/build.sh
	./plugins/wasm/kugou/build.sh
	mkdir -p $(PACKAGES)
	cp plugins/wasm/*/dist/wildstring-*.zip $(PACKAGES)/

test-v2: v2
	npm --prefix $(NODE_DIR) test
	uv run --frozen ruff check
	uv run --frozen ruff format --check
	uv run --frozen pytest -q

test-v3: v3
	node --test tests/wasm-contract.test.mjs

audit:
	npm --prefix $(NODE_DIR) audit --audit-level=low

source-providers-check:
	uv run --frozen python scripts/vendor_source_providers.py --check
