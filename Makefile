export PATH := $(HOME)/.cargo/bin:$(PATH)

BUILD_DIR   ?= $(CURDIR)/build
COS_IDL     ?= $(CURDIR)/../cos-idl
COS_SDK     := $(CURDIR)/../cos-sdk
TOOLCHAIN   := $(shell sed -n 's/^channel = "\(.*\)"/\1/p' $(CURDIR)/rust-toolchain.toml)
HOST_TRIPLE := $(shell rustc -vV | sed -n 's/^host: //p')

C_APPS   := $(wildcard c/apps/*)
IDL_APPS := cos_store draft fair_worker mem_stream redactor
IDL      := $(IDL_APPS:%=idl/apps/%.cos)

.PHONY: all rust-apps c-apps $(C_APPS) test test-rust codegen codegen-check

# Every program lands in BUILD_DIR as <name>.elf.
all: rust-apps c-apps

rust-apps:
	cargo build --release --bins \
		--target-dir $(BUILD_DIR)/examples-target --artifact-dir $(BUILD_DIR)

c-apps: $(C_APPS)

$(C_APPS):
	$(MAKE) -C $@ BUILD_DIR=$(BUILD_DIR)

test: codegen-check test-rust all

host_test = (cd /tmp && RUSTUP_TOOLCHAIN=$(TOOLCHAIN) cargo test $(2) \
	--manifest-path $(CURDIR)/crates/$(1)/Cargo.toml \
	--target $(HOST_TRIPLE) --target-dir $(BUILD_DIR)/examples-host-target)

test-rust:
	$(call host_test,upper)
	$(call host_test,cos-store,--lib)
	$(call host_test,passive-formats,--lib)

# Build the host compiler from its own directory to avoid the bare-metal target.
cos_idl = (cd $(COS_IDL) && cargo build --quiet) && \
	bin=$(COS_IDL)/target/debug/cos-idl && \
	$$bin $(1) --include $(COS_SDK)/idl --c-dir c/include/cos/gen $(IDL) && \
	for app in $(IDL_APPS); do \
		$$bin $(1) --include $(COS_SDK)/idl \
			--rust crates/$$(echo $$app | tr _ -)/src/generated.rs \
			idl/apps/$$app.cos || exit 1; \
	done

codegen:
	$(call cos_idl)

codegen-check:
	$(call cos_idl,--check)
