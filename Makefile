.PHONY: check fmt-check fmt lint test run build desktop-dev desktop-build clean migrate-up migrate-down migrate-status migrate-create

check: fmt-check lint test
	@echo "All ExaDrop quality checks passed successfully!"

fmt-check:
	cargo fmt --all -- --check

fmt:
	cargo fmt --all

lint:
	cargo clippy --workspace --all-targets -- -D warnings

test:
	cargo test --workspace

run:
	cargo run --bin exadrop-server

build:
	cargo build --release --bin exadrop-server

desktop-dev:
	npx -y @tauri-apps/cli@2 dev

desktop-build:
	npx -y @tauri-apps/cli@2 build

# SQLite Migration & Rollback commands
migrate-up:
	cargo run --bin migrate -- up

migrate-down:
	cargo run --bin migrate -- down

migrate-status:
	cargo run --bin migrate -- status

migrate-create:
	@if [ -z "$(name)" ]; then echo "Error: Please specify migration name: make migrate-create name=migration_name"; exit 1; fi
	cargo run --bin migrate -- create $(name)

clean:
	cargo clean
