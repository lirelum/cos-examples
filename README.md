# cos-examples

Sample programs and services for Capability OS, written against
[`cos-sdk`](https://github.com/lirelum/cos-sdk/blob/main/README.md). The [system tests](https://github.com/lirelum/cos-system/blob/main/README.md#choose-a-test)
run the examples in QEMU.

| Program | Shows |
| --- | --- |
| [`upper`](crates/upper/src/main.rs), [`c-filter`](c/apps/c-filter/main.c) | Stream filters with arguments and environment variables |
| [`draft`](crates/draft/src/main.rs), [`c-draft`](c/apps/c-draft/main.c) | Separate edit and review capabilities, checkpointed state |
| [`redactor`](crates/redactor/src/main.rs), [`c-redactor`](c/apps/c-redactor/main.c) | Output buffers funded by the caller |
| [`fair-worker`](crates/fair-worker/src/main.rs) | Scheduling work for several clients |
| [`mem-stream`](crates/mem-stream/src/main.rs) | An active object serving byte streams |
| [`cos-store`](crates/cos-store/src/main.rs) | Crash-safe storage on a block device |
| [`passive-formats`](crates/passive-formats/src/lib.rs), [`c-passive-bmp`](c/apps/c-passive-bmp/main.c) | Restricted handlers for text and image data |

[`case-support`](crates/case-support/src/lib.rs) holds the server loop and test
helpers that `draft`, `redactor` and `fair-worker` share.

## Build

Install Git, rustup, GNU Make and `aarch64-linux-gnu-gcc`. The
[Makefile](Makefile) fetches the pinned SDK and Rust IDL compiler into
`deps/` as needed. Plain `make` runs setup only.

```sh
make all        # every program, as build/<name>.elf
make test       # binding drift, host tests, then every program
make codegen    # regenerate bindings after editing idl/
```

Run `just test-c-interop` in `cos-system` to check Rust and C11 together.
To start your own program, use the [SDK templates](https://github.com/lirelum/cos-sdk/blob/main/README.md#write-a-program).
