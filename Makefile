export PATH := $(HOME)/.cargo/bin:$(PATH)

BUILD_DIR   ?= $(CURDIR)/build
DEPS_DIR    := $(CURDIR)/deps
COS_IDL_REPO := https://github.com/lirelum/cos-idl.git
COS_IDL_REV  := 6380eb570e7134a4dfda4443a0d07bb8cccb675c
COS_SDK_REPO := https://github.com/lirelum/cos-sdk.git
COS_SDK_REV  := b67b28177e2df7b62e293da6c0c786f06f071671
COS_IDL     ?= $(DEPS_DIR)/cos-idl
COS_SDK     ?= $(DEPS_DIR)/cos-sdk
TOOLCHAIN   := $(shell sed -n 's/^channel = "\(.*\)"/\1/p' $(CURDIR)/rust-toolchain.toml)
HOST_TRIPLE := $(shell rustc -vV | sed -n 's/^host: //p')

C_APPS   := $(wildcard c/apps/*)
IDL_APPS := cos_store draft fair_worker mem_stream redactor
IDL      := $(IDL_APPS:%=idl/apps/%.cos)

.PHONY: all setup rust-apps c-apps $(C_APPS) test test-rust codegen codegen-check

setup: $(DEPS_DIR)/cos-idl $(DEPS_DIR)/cos-sdk

$(DEPS_DIR)/cos-idl:
	mkdir -p $(DEPS_DIR)
	git clone $(COS_IDL_REPO) $@
	git -C $@ checkout $(COS_IDL_REV)

$(DEPS_DIR)/cos-sdk:
	mkdir -p $(DEPS_DIR)
	git clone $(COS_SDK_REPO) $@
	git -C $@ checkout $(COS_SDK_REV)

ensure_sdk = if [ ! -d "$(COS_SDK)" ]; then \
	mkdir -p "$(dir $(COS_SDK))" && \
	git clone "$(COS_SDK_REPO)" "$(COS_SDK)" && \
	git -C "$(COS_SDK)" checkout "$(COS_SDK_REV)"; \
fi

ensure_idl = if [ ! -d "$(COS_IDL)" ]; then \
	mkdir -p "$(dir $(COS_IDL))" && \
	git clone "$(COS_IDL_REPO)" "$(COS_IDL)" && \
	git -C "$(COS_IDL)" checkout "$(COS_IDL_REV)"; \
fi

# Every program lands in BUILD_DIR as <name>.elf.
all: rust-apps c-apps

rust-apps:
	@$(call ensure_sdk)
	cargo build --release --bins \
		--target-dir $(BUILD_DIR)/examples-target --artifact-dir $(BUILD_DIR)

c-apps: $(C_APPS)

$(C_APPS):
	@$(call ensure_sdk)
	$(MAKE) -C $@ BUILD_DIR=$(BUILD_DIR) COS_SDK=$(COS_SDK)

test: codegen-check test-rust all

host_test = (cd /tmp && RUSTUP_TOOLCHAIN=$(TOOLCHAIN) cargo test $(2) \
	--manifest-path $(CURDIR)/crates/$(1)/Cargo.toml \
	--target $(HOST_TRIPLE) --target-dir $(BUILD_DIR)/examples-host-target)

test-rust:
	$(call host_test,upper)
	$(call host_test,cos-store,--lib)
	$(call host_test,passive-formats,--lib)

# Build the host compiler from its own directory to avoid the bare-metal target.
cos_idl = $(call ensure_idl) && $(call ensure_sdk) && \
	(cd $(COS_IDL) && cargo build --quiet) && \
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
