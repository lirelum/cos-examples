# cos-examples

Sample programs and services for Capability OS, written against
[`cos-sdk`](../cos-sdk/README.md). The `capability-os` integration suite runs all
of them.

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

Keep `cos-sdk` and `cos-idl` checked out beside this repository.

```sh
make            # every program, as build/<name>.elf
make test       # binding drift, host tests, then every program
make codegen    # regenerate bindings after editing idl/
```

To start your own program, use the templates in `cos-sdk` instead of copying one
of these.
