.PHONY: fix

# Applies every automatic fix in turn, then fails on whatever is left to do by
# hand: only the ast-grep rules with a `fix:` change code, the rest report.
# Cargo refuses to fix a tree with uncommitted changes unless allowed to, and
# that is the usual state mid-change, so review the fixes with `git diff`.
# The fixes can leave stray whitespace, so rustfmt runs last, even when
# ast-grep has found something, and the target still fails if it did.
fix:
	cargo build --all-targets
	cargo clippy --fix --allow-dirty --allow-staged --all-targets
	cargo fix --allow-dirty --allow-staged --all-targets
	ast-grep scan --update-all; found=$$?; cargo fmt; exit $$found
